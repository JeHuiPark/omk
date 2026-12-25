//! Markdown-based Persistent Knowledge Storage (`EPIC-VAULT-01`).
//!
//! Defines the [`DocumentStore`] abstraction and [`LocalMarkdownDocumentStore`] implementation,
//! enforcing UTF-8 `.md` files with YAML Frontmatter, atomic file replacements, and strict
//! path traversal protection.

use crate::domain::{
    KnowledgeEntity, OmkError, SourceClass, SourceProvenance, SourceType, SyncMetadata,
    SyncStrategy, VaultFileMetadata, VaultSyncPolicy,
};
use std::borrow::Cow;
use std::fs::{self, File};
use std::io::Write;
use std::os::raw::c_int;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Instant, UNIX_EPOCH};
use yaml_rust2::{Yaml, YamlLoader};

extern "C" {
    fn fsync(fd: c_int) -> c_int;
}

/// Storage abstraction for the Single Source of Truth (SSOT) Markdown Vault (`docs/architecture.md` §5.1).
pub trait DocumentStore: Send + Sync {
    /// Persists a [`KnowledgeEntity`] as a Markdown file with YAML Frontmatter.
    ///
    /// # Errors
    /// Returns [`OmkError::AccessDenied`] if the ID attempts path traversal, or
    /// [`OmkError::InternalError`] on file system failure.
    fn put_document(&self, entity: &KnowledgeEntity) -> Result<String, OmkError>;

    /// Persists a [`KnowledgeEntity`] and returns `(relative_path, vault_write_us, vault_fsync_us)`
    /// (`REQ-OBS-001`).
    ///
    /// # Errors
    /// Returns the same errors as [`DocumentStore::put_document`].
    fn put_document_timed(&self, entity: &KnowledgeEntity) -> Result<(String, u64, u64), OmkError> {
        let start = Instant::now();
        let rel = self.put_document(entity)?;
        Ok((rel, start.elapsed().as_micros() as u64, 0))
    }

    /// Persists a [`KnowledgeEntity`] and returns `(relative_path, vault_write_us, vault_fsync_us, file_mtime_ns, file_size)`
    /// (`REQ-PERF-002`, `MET-STATIC-04`).
    ///
    /// # Errors
    /// Returns the same errors as [`DocumentStore::put_document`].
    fn put_document_with_meta(
        &self,
        entity: &KnowledgeEntity,
    ) -> Result<(String, u64, u64, i64, i64), OmkError> {
        let (rel, write_us, fsync_us) = self.put_document_timed(entity)?;
        Ok((rel, write_us, fsync_us, 0, 0))
    }

    /// Loads a [`KnowledgeEntity`] by its document ID.
    ///
    /// # Errors
    /// Returns [`OmkError::NotFound`] if the document does not exist, [`OmkError::AccessDenied`]
    /// if the ID is unsafe, or [`OmkError::InternalError`] on I/O failure.
    fn get_document(&self, id: &str) -> Result<KnowledgeEntity, OmkError>;

    /// Loads a [`KnowledgeEntity`] by ID and returns `(entity, vault_read_us, markdown_parse_us)`
    /// (`REQ-OBS-001`).
    ///
    /// # Errors
    /// Returns the same errors as [`DocumentStore::get_document`].
    fn get_document_timed(&self, id: &str) -> Result<(KnowledgeEntity, u64, u64), OmkError> {
        let start = Instant::now();
        let doc = self.get_document(id)?;
        Ok((doc, start.elapsed().as_micros() as u64, 0))
    }

    /// Deletes a document from the Vault by ID.
    ///
    /// # Errors
    /// Returns [`OmkError::NotFound`] if the document is missing or [`OmkError::AccessDenied`]
    /// if the ID is invalid.
    fn delete_document(&self, id: &str) -> Result<(), OmkError>;

    /// Lists all [`KnowledgeEntity`] documents currently stored in the Vault (used for full reconciliation/`fsck`).
    ///
    /// # Errors
    /// Returns [`OmkError::InternalError`] if reading the Vault directory fails.
    fn list_documents(&self) -> Result<Vec<KnowledgeEntity>, OmkError>;

    /// Lists lightweight file metadata (`id`, `file_mtime_ns`, `file_size`) for all `.md` files in the Vault
    /// without reading or parsing their Markdown bodies (`REQ-PERF-002`, `MET-STATIC-04`).
    ///
    /// Returns `Ok(None)` for in-memory mock implementations that do not track OS file timestamps.
    ///
    /// # Errors
    /// Returns [`OmkError::InternalError`] if scanning the directory fails.
    fn list_document_metadata(&self) -> Result<Option<Vec<VaultFileMetadata>>, OmkError> {
        Ok(None)
    }
}

/// Local file system implementation of [`DocumentStore`] storing `.md` files in a dedicated root directory.
#[derive(Debug, Clone)]
pub struct LocalMarkdownDocumentStore {
    root_dir: PathBuf,
    sync_policy: VaultSyncPolicy,
    parse_counter: Arc<AtomicUsize>,
    write_counter: Arc<AtomicUsize>,
}

impl LocalMarkdownDocumentStore {
    /// Creates or opens a local Markdown Vault at `root_dir` with default `FsyncEachWrite` durability.
    ///
    /// # Errors
    /// Returns [`OmkError::InternalError`] if the directory cannot be created or canonicalized.
    pub fn new<P: AsRef<Path>>(root_dir: P) -> Result<Self, OmkError> {
        let path = root_dir.as_ref();
        fs::create_dir_all(path).map_err(|e| {
            OmkError::InternalError(format!(
                "Failed to initialize Vault directory '{}': {}",
                path.display(),
                e
            ))
        })?;
        let canonical = fs::canonicalize(path).map_err(|e| {
            OmkError::InternalError(format!(
                "Failed to canonicalize Vault directory '{}': {}",
                path.display(),
                e
            ))
        })?;
        Ok(Self {
            root_dir: canonical,
            sync_policy: VaultSyncPolicy::FsyncEachWrite,
            parse_counter: Arc::new(AtomicUsize::new(0)),
            write_counter: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// Configures the disk synchronization policy (`FsyncEachWrite` vs `AtomicRenameOnly`, `REQ-PERF-005`).
    pub fn with_sync_policy(mut self, policy: VaultSyncPolicy) -> Self {
        self.sync_policy = policy;
        self
    }

    /// Updates the disk synchronization policy in place (`REQ-PERF-005`).
    pub fn set_sync_policy(&mut self, policy: VaultSyncPolicy) {
        self.sync_policy = policy;
    }

    /// Returns the cumulative number of Markdown files read and parsed from disk (`REQ-PERF-006`, `MET-STATIC-04`).
    pub fn parse_count(&self) -> usize {
        self.parse_counter.load(Ordering::SeqCst)
    }

    /// Returns the cumulative number of Markdown documents written to disk (`REQ-PERF-006`).
    pub fn write_count(&self) -> usize {
        self.write_counter.load(Ordering::SeqCst)
    }

    /// Resets the static instrumentation counters (`parse_count` and `write_count`) to zero (`REQ-PERF-006`).
    pub fn reset_counters(&self) {
        self.parse_counter.store(0, Ordering::SeqCst);
        self.write_counter.store(0, Ordering::SeqCst);
    }

    /// Returns the canonical root directory path of the Vault.
    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    /// Validates a document ID to prevent Path Traversal (`REQ-VAULT-002`) and resolves its `.md` path.
    ///
    /// # Errors
    /// Returns [`OmkError::AccessDenied`] if `id` contains path separators, `..`, or illegal characters.
    pub fn resolve_safe_path(&self, id: &str) -> Result<PathBuf, OmkError> {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return Err(OmkError::InvalidParams(
                "Document ID cannot be empty".to_string(),
            ));
        }
        let stem = trimmed.strip_suffix(".md").unwrap_or(trimmed);
        if stem.is_empty()
            || stem.contains("..")
            || stem.contains('/')
            || stem.contains('\\')
            || stem.contains('\0')
            || stem.starts_with('.')
        {
            return Err(OmkError::AccessDenied(format!(
                "Path traversal or unsafe document ID blocked: '{}'",
                id
            )));
        }
        if !stem
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        {
            return Err(OmkError::AccessDenied(format!(
                "Document ID '{}' contains disallowed characters (only [a-zA-Z0-9_-] allowed)",
                id
            )));
        }
        let target = self.root_dir.join(format!("{}.md", stem));
        if !target.starts_with(&self.root_dir) {
            return Err(OmkError::AccessDenied(format!(
                "Resolved path escapes Vault root: '{}'",
                id
            )));
        }
        Ok(target)
    }

    /// Sanitizes an arbitrary string (such as a title or external ID) into a safe document ID.
    pub fn sanitize_id(raw: &str) -> String {
        let mut out = String::new();
        let mut prev_sep = false;
        for ch in raw.trim().chars() {
            if ch.is_ascii_alphanumeric() {
                out.push(ch.to_ascii_lowercase());
                prev_sep = false;
            } else if matches!(ch, '-' | '_' | ' ' | ':' | '/') {
                if !out.is_empty() && !prev_sep {
                    out.push('-');
                    prev_sep = true;
                }
            }
        }
        while out.ends_with('-') {
            out.pop();
        }
        if out.is_empty() {
            let mut hash: u64 = 0xcbf29ce484222325;
            for b in raw.as_bytes() {
                hash ^= u64::from(*b);
                hash = hash.wrapping_mul(0x100000001b3);
            }
            format!("doc-{:016x}", hash)
        } else {
            out
        }
    }

    /// Serializes a [`KnowledgeEntity`] into Markdown with YAML Frontmatter (`EPIC-DATA-01` §3.1).
    pub fn render_markdown(entity: &KnowledgeEntity) -> String {
        let mut out = String::new();
        out.push_str("---\n");
        out.push_str(&format!("id: \"{}\"\n", escape_yaml_str(&entity.id)));
        out.push_str(&format!("title: \"{}\"\n", escape_yaml_str(&entity.title)));
        out.push_str("source:\n");
        out.push_str(&format!("  class: \"{}\"\n", entity.source.class.as_str()));
        out.push_str(&format!(
            "  type: \"{}\"\n",
            entity.source.source_type.as_str()
        ));
        out.push_str(&format!(
            "  provider: \"{}\"\n",
            escape_yaml_str(&entity.source.provider)
        ));
        if let Some(ref uri) = entity.source.uri {
            out.push_str(&format!("  uri: \"{}\"\n", escape_yaml_str(uri)));
        }
        if let Some(ref ext_id) = entity.source.external_id {
            out.push_str(&format!(
                "  external_id: \"{}\"\n",
                escape_yaml_str(ext_id)
            ));
        }
        out.push_str("sync:\n");
        out.push_str(&format!(
            "  strategy: \"{}\"\n",
            entity.sync.strategy.as_str()
        ));
        out.push_str(&format!(
            "  last_synced_at: \"{}\"\n",
            escape_yaml_str(&entity.sync.last_synced_at)
        ));
        out.push_str(&format!(
            "  version_hash: \"{}\"\n",
            escape_yaml_str(&entity.sync.version_hash)
        ));
        out.push_str("metrics:\n");
        out.push_str(&format!("  authority: {}\n", entity.authority));
        let tags_rendered: Vec<String> = entity
            .tags
            .iter()
            .map(|t| format!("\"{}\"", escape_yaml_str(t)))
            .collect();
        out.push_str(&format!("tags: [{}]\n", tags_rendered.join(", ")));
        if let Some(ref author) = entity.author {
            out.push_str(&format!("author: \"{}\"\n", escape_yaml_str(author)));
        }
        if let Some(ref state) = entity.state {
            out.push_str(&format!("state: \"{}\"\n", escape_yaml_str(state)));
        }
        out.push_str(&format!("created_at: {}\n", entity.created_at));
        out.push_str("---\n");
        out.push_str(&entity.content);
        if !entity.content.ends_with('\n') {
            out.push('\n');
        }
        out
    }

    /// Parses a Markdown file with YAML 1.2 Frontmatter back into a [`KnowledgeEntity`] (`REQ-VAULT-001`, `REQ-VAULT-002`).
    ///
    /// Supports both LF (`\n`) and Windows CRLF (`\r\n`) line endings, inline flow sequences,
    /// multi-line block sequences (e.g. `tags:\n  - ...`), and quoted YAML scalars containing
    /// commas, colons, or escape sequences.
    ///
    /// # Errors
    /// Returns [`OmkError::InternalError`] if the frontmatter delimiters are missing or the YAML
    /// block is malformed, or [`OmkError::InvalidParams`] if an enum field has an invalid value.
    pub fn parse_markdown(fallback_id: &str, raw: &str) -> Result<KnowledgeEntity, OmkError> {
        let without_bom = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let normalized: Cow<'_, str> = if without_bom.contains("\r\n") {
            Cow::Owned(without_bom.replace("\r\n", "\n"))
        } else {
            Cow::Borrowed(without_bom)
        };

        let (yaml_block, body_raw) = split_yaml_frontmatter(fallback_id, normalized.as_ref())?;
        let content = body_raw.strip_suffix('\n').unwrap_or(body_raw).to_string();

        let mut id = fallback_id.to_string();
        let mut title = fallback_id.to_string();
        let mut source_class = SourceClass::UserExplicit;
        let mut source_type = SourceType::General;
        let mut provider = "local".to_string();
        let mut uri = None;
        let mut external_id = None;
        let mut sync_strategy = None;
        let mut last_synced_at = "1970-01-01T00:00:00Z".to_string();
        let mut version_hash = String::new();
        let mut authority = None;
        let mut tags = Vec::new();
        let mut author = None;
        let mut state = None;
        let mut created_at: i64 = 0;

        if !yaml_block.trim().is_empty() {
            let docs = YamlLoader::load_from_str(yaml_block).map_err(|e| {
                OmkError::InternalError(format!(
                    "Failed to parse YAML frontmatter for '{}': {}",
                    fallback_id, e
                ))
            })?;

            if let Some(root) = docs.first() {
                match root {
                    Yaml::Null => {}
                    Yaml::Hash(_) => {
                        if let Some(v) = yaml_lookup(root, "id").and_then(yaml_scalar_to_string) {
                            id = v;
                        }
                        if let Some(v) = yaml_lookup(root, "title").and_then(yaml_scalar_to_string)
                        {
                            title = v;
                        }
                        if let Some(v) = yaml_lookup(root, "tags") {
                            tags = yaml_to_tags(v);
                        }
                        if let Some(v) = yaml_lookup(root, "author").and_then(yaml_scalar_to_string)
                        {
                            author = Some(v);
                        }
                        if let Some(v) = yaml_lookup(root, "state").and_then(yaml_scalar_to_string)
                        {
                            state = Some(v);
                        }
                        if let Some(v) = yaml_lookup(root, "created_at").and_then(yaml_to_i64) {
                            created_at = v;
                        }

                        if let Some(source_node) = yaml_lookup(root, "source") {
                            if let Some(v) =
                                yaml_lookup(source_node, "class").and_then(yaml_scalar_to_string)
                            {
                                source_class = SourceClass::from_str(&v)?;
                            }
                            if let Some(v) =
                                yaml_lookup(source_node, "type").and_then(yaml_scalar_to_string)
                            {
                                source_type = SourceType::from_str(&v)?;
                            }
                            if let Some(v) =
                                yaml_lookup(source_node, "provider").and_then(yaml_scalar_to_string)
                            {
                                provider = v;
                            }
                            if let Some(v) =
                                yaml_lookup(source_node, "uri").and_then(yaml_scalar_to_string)
                            {
                                uri = Some(v);
                            }
                            if let Some(v) = yaml_lookup(source_node, "external_id")
                                .and_then(yaml_scalar_to_string)
                            {
                                external_id = Some(v);
                            }
                        }

                        if let Some(sync_node) = yaml_lookup(root, "sync") {
                            if let Some(v) =
                                yaml_lookup(sync_node, "strategy").and_then(yaml_scalar_to_string)
                            {
                                sync_strategy = Some(SyncStrategy::from_str(&v)?);
                            }
                            if let Some(v) = yaml_lookup(sync_node, "last_synced_at")
                                .and_then(yaml_scalar_to_string)
                            {
                                last_synced_at = v;
                            }
                            if let Some(v) = yaml_lookup(sync_node, "version_hash")
                                .and_then(yaml_scalar_to_string)
                            {
                                version_hash = v;
                            }
                        }

                        if let Some(metrics_node) = yaml_lookup(root, "metrics") {
                            if let Some(v) =
                                yaml_lookup(metrics_node, "authority").and_then(yaml_to_f64)
                            {
                                authority = Some(v);
                            }
                        }
                    }
                    _ => {
                        return Err(OmkError::InternalError(format!(
                            "YAML frontmatter for '{}' must be a key-value mapping",
                            fallback_id
                        )));
                    }
                }
            }
        }

        let final_strategy = sync_strategy.unwrap_or_else(|| source_type.default_sync_strategy());
        let final_authority = authority.unwrap_or_else(|| source_class.default_authority());
        if version_hash.is_empty() {
            version_hash =
                KnowledgeEntity::compute_version_hash(&title, &content, &tags, state.as_deref());
        }

        Ok(KnowledgeEntity {
            id,
            title,
            source: SourceProvenance {
                class: source_class,
                source_type,
                provider,
                uri,
                external_id,
            },
            sync: SyncMetadata {
                strategy: final_strategy,
                last_synced_at,
                version_hash,
            },
            authority: final_authority,
            tags,
            author,
            state,
            created_at,
            content,
        })
    }
}

impl DocumentStore for LocalMarkdownDocumentStore {
    fn put_document(&self, entity: &KnowledgeEntity) -> Result<String, OmkError> {
        let (rel, _, _, _, _) = self.put_document_with_meta(entity)?;
        Ok(rel)
    }

    fn put_document_timed(&self, entity: &KnowledgeEntity) -> Result<(String, u64, u64), OmkError> {
        let (rel, write_us, fsync_us, _, _) = self.put_document_with_meta(entity)?;
        Ok((rel, write_us, fsync_us))
    }

    fn put_document_with_meta(
        &self,
        entity: &KnowledgeEntity,
    ) -> Result<(String, u64, u64, i64, i64), OmkError> {
        let write_start = Instant::now();
        let target_path = self.resolve_safe_path(&entity.id)?;
        let markdown = Self::render_markdown(entity);

        // Atomic write via temporary file in the same directory + optional fsync + rename
        let tmp_name = format!(
            ".{}.md.tmp.{}",
            entity.id,
            std::process::id()
        );
        let tmp_path = self.root_dir.join(tmp_name);

        let fsync_us: u64;
        {
            let mut file = File::create(&tmp_path).map_err(|e| {
                OmkError::InternalError(format!(
                    "Failed to create temporary Vault file '{}': {}",
                    tmp_path.display(),
                    e
                ))
            })?;
            file.write_all(markdown.as_bytes()).map_err(|e| {
                OmkError::InternalError(format!(
                    "Failed to write temporary Vault file '{}': {}",
                    tmp_path.display(),
                    e
                ))
            })?;
            if self.sync_policy == VaultSyncPolicy::FsyncEachWrite {
                let fsync_start = Instant::now();
                let rc = unsafe { fsync(file.as_raw_fd()) };
                if rc != 0 {
                    return Err(OmkError::InternalError(format!(
                        "Failed to fsync temporary Vault file '{}'",
                        tmp_path.display()
                    )));
                }
                fsync_us = (fsync_start.elapsed().as_micros() as u64).max(1);
            } else {
                fsync_us = 0;
            }
        }

        fs::rename(&tmp_path, &target_path).map_err(|e| {
            let _ = fs::remove_file(&tmp_path);
            OmkError::InternalError(format!(
                "Failed to atomically replace Vault file '{}': {}",
                target_path.display(),
                e
            ))
        })?;
        self.write_counter.fetch_add(1, Ordering::SeqCst);

        let (file_mtime_ns, file_size) = fs::metadata(&target_path)
            .ok()
            .map(|m| extract_mtime_and_size(&m))
            .unwrap_or((0, markdown.len() as i64));

        let total_vault_us = write_start.elapsed().as_micros() as u64;
        let vault_write_us = total_vault_us.saturating_sub(fsync_us);

        Ok((
            format!("{}.md", entity.id),
            vault_write_us,
            fsync_us,
            file_mtime_ns,
            file_size,
        ))
    }

    fn get_document(&self, id: &str) -> Result<KnowledgeEntity, OmkError> {
        let (doc, _, _) = self.get_document_timed(id)?;
        Ok(doc)
    }

    fn get_document_timed(&self, id: &str) -> Result<(KnowledgeEntity, u64, u64), OmkError> {
        let read_start = Instant::now();
        let target_path = self.resolve_safe_path(id)?;
        if !target_path.exists() {
            return Err(OmkError::NotFound(format!(
                "Knowledge document '{}' not found in Vault",
                id
            )));
        }
        let raw = fs::read_to_string(&target_path).map_err(|e| {
            OmkError::InternalError(format!(
                "Failed to read Vault file '{}': {}",
                target_path.display(),
                e
            ))
        })?;
        let vault_read_us = read_start.elapsed().as_micros() as u64;

        let parse_start = Instant::now();
        self.parse_counter.fetch_add(1, Ordering::SeqCst);
        let clean_id = id.trim().strip_suffix(".md").unwrap_or(id.trim());
        let entity = Self::parse_markdown(clean_id, &raw)?;
        let markdown_parse_us = parse_start.elapsed().as_micros() as u64;

        Ok((entity, vault_read_us, markdown_parse_us))
    }

    fn delete_document(&self, id: &str) -> Result<(), OmkError> {
        let target_path = self.resolve_safe_path(id)?;
        if !target_path.exists() {
            return Err(OmkError::NotFound(format!(
                "Knowledge document '{}' not found in Vault",
                id
            )));
        }
        fs::remove_file(&target_path).map_err(|e| {
            OmkError::InternalError(format!(
                "Failed to delete Vault file '{}': {}",
                target_path.display(),
                e
            ))
        })
    }

    fn list_documents(&self) -> Result<Vec<KnowledgeEntity>, OmkError> {
        let entries = fs::read_dir(&self.root_dir).map_err(|e| {
            OmkError::InternalError(format!(
                "Failed to read Vault directory '{}': {}",
                self.root_dir.display(),
                e
            ))
        })?;
        let mut docs = Vec::new();
        for entry_res in entries {
            let entry = entry_res.map_err(|e| {
                OmkError::InternalError(format!("Failed to read directory entry: {}", e))
            })?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let file_name = match path.file_name().and_then(|s| s.to_str()) {
                Some(name) if !name.starts_with('.') && name.ends_with(".md") => name,
                _ => continue,
            };
            let stem = file_name.strip_suffix(".md").unwrap_or(file_name);
            let raw = fs::read_to_string(&path).map_err(|e| {
                OmkError::InternalError(format!(
                    "Failed to read Vault file '{}': {}",
                    path.display(),
                    e
                ))
            })?;
            self.parse_counter.fetch_add(1, Ordering::SeqCst);
            if let Ok(entity) = Self::parse_markdown(stem, &raw) {
                docs.push(entity);
            }
        }
        docs.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(docs)
    }

    fn list_document_metadata(&self) -> Result<Option<Vec<VaultFileMetadata>>, OmkError> {
        let entries = fs::read_dir(&self.root_dir).map_err(|e| {
            OmkError::InternalError(format!(
                "Failed to read Vault directory '{}': {}",
                self.root_dir.display(),
                e
            ))
        })?;
        let mut meta_list = Vec::new();
        for entry_res in entries {
            let entry = entry_res.map_err(|e| {
                OmkError::InternalError(format!("Failed to read directory entry: {}", e))
            })?;
            let file_name = entry.file_name();
            let Some(name_str) = file_name.to_str() else {
                continue;
            };
            if name_str.starts_with('.') || !name_str.ends_with(".md") {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let stem = name_str.strip_suffix(".md").unwrap_or(name_str);
            let (file_mtime_ns, file_size) = extract_mtime_and_size(&meta);
            meta_list.push(VaultFileMetadata {
                id: stem.to_string(),
                file_mtime_ns,
                file_size,
            });
        }
        meta_list.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(Some(meta_list))
    }
}

fn extract_mtime_and_size(meta: &fs::Metadata) -> (i64, i64) {
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos().min(i64::MAX as u128) as i64)
        .unwrap_or(0);
    let size = meta.len().min(i64::MAX as u64) as i64;
    (mtime_ns, size)
}

fn escape_yaml_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

fn split_yaml_frontmatter<'a>(
    fallback_id: &str,
    normalized: &'a str,
) -> Result<(&'a str, &'a str), OmkError> {
    let rest = normalized.strip_prefix("---\n").ok_or_else(|| {
        OmkError::InternalError(format!(
            "Document '{}' is missing opening YAML frontmatter delimiter '---'",
            fallback_id
        ))
    })?;
    if let Some(after_empty) = rest.strip_prefix("---\n") {
        return Ok(("", after_empty));
    }
    if rest == "---" {
        return Ok(("", ""));
    }
    if let Some(end_idx) = rest.find("\n---\n") {
        return Ok((&rest[..end_idx], &rest[end_idx + 5..]));
    }
    if let Some(yaml_only) = rest.strip_suffix("\n---") {
        return Ok((yaml_only, ""));
    }
    Err(OmkError::InternalError(format!(
        "Document '{}' is missing closing YAML frontmatter delimiter '---'",
        fallback_id
    )))
}

fn yaml_lookup<'a>(node: &'a Yaml, key: &str) -> Option<&'a Yaml> {
    let Yaml::Hash(map) = node else {
        return None;
    };
    map.get(&Yaml::String(key.to_string()))
        .filter(|v| !matches!(v, Yaml::BadValue | Yaml::Null))
}

fn yaml_scalar_to_string(node: &Yaml) -> Option<String> {
    match node {
        Yaml::String(s) => Some(s.clone()),
        Yaml::Integer(i) => Some(i.to_string()),
        Yaml::Real(r) => Some(r.clone()),
        Yaml::Boolean(b) => Some(b.to_string()),
        Yaml::Null | Yaml::BadValue | Yaml::Array(_) | Yaml::Hash(_) | Yaml::Alias(_) => None,
    }
}

fn yaml_to_f64(node: &Yaml) -> Option<f64> {
    match node {
        Yaml::Real(r) => r.parse::<f64>().ok().filter(|n| n.is_finite()),
        Yaml::Integer(i) => Some(*i as f64),
        Yaml::String(s) => s.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
        _ => None,
    }
}

fn yaml_to_i64(node: &Yaml) -> Option<i64> {
    match node {
        Yaml::Integer(i) => Some(*i),
        Yaml::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn yaml_to_tags(node: &Yaml) -> Vec<String> {
    match node {
        Yaml::Array(items) => items
            .iter()
            .filter_map(yaml_scalar_to_string)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        other => yaml_scalar_to_string(other)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .into_iter()
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_path_traversal_blocked() {
        let tmp = std::env::temp_dir().join(format!("omk_vault_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let store = LocalMarkdownDocumentStore::new(&tmp).expect("create store");

        assert!(matches!(
            store.resolve_safe_path("../secret"),
            Err(OmkError::AccessDenied(_))
        ));
        assert!(matches!(
            store.resolve_safe_path("/etc/passwd"),
            Err(OmkError::AccessDenied(_))
        ));
        assert!(matches!(
            store.resolve_safe_path("nested/file"),
            Err(OmkError::AccessDenied(_))
        ));
        assert!(store.resolve_safe_path("valid-doc_01").is_ok());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_markdown_roundtrip_and_atomic_put() {
        let tmp = std::env::temp_dir().join(format!("omk_vault_rt_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let store = LocalMarkdownDocumentStore::new(&tmp).expect("create store");

        let entity = KnowledgeEntity {
            id: "payment-arch-01".to_string(),
            title: "Payment System Architecture".to_string(),
            source: SourceProvenance {
                class: SourceClass::ExternalSync,
                source_type: SourceType::Wiki,
                provider: "confluence".to_string(),
                uri: Some("https://confluence.example.com/pages/123".to_string()),
                external_id: Some("PAGE-123".to_string()),
            },
            sync: SyncMetadata {
                strategy: SyncStrategy::UpsertFull,
                last_synced_at: "2026-07-17T16:15:00Z".to_string(),
                version_hash: "a1b2c3d4e5f60718".to_string(),
            },
            authority: 0.9,
            tags: vec!["architecture".to_string(), "payment".to_string()],
            author: Some("alice@company.com".to_string()),
            state: None,
            created_at: 1_752_768_900,
            content: "# Overview\nThis is the payment architecture specification.".to_string(),
        };

        let rel_path = store.put_document(&entity).expect("put document");
        assert_eq!(rel_path, "payment-arch-01.md");

        let loaded = store.get_document("payment-arch-01").expect("get document");
        assert_eq!(loaded, entity);

        let all = store.list_documents().expect("list documents");
        assert_eq!(all.len(), 1);
        assert_eq!(all[0], entity);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_yaml12_block_sequence_tags_quoted_commas_colons_and_crlf() {
        // 1. Multi-line YAML block sequence tags with colons, commas, quotes, and integer scalars
        let block_md = concat!(
            "\u{feff}---\r\n",
            "id: \"manual-edit-01\"\r\n",
            "title: \"Manual Edit: Tag & CRLF Test\"\r\n",
            "source:\r\n",
            "  class: USER_EXPLICIT\r\n",
            "  type: WIKI\r\n",
            "  provider: local\r\n",
            "metrics:\r\n",
            "  authority: 1\r\n",
            "tags:\r\n",
            "  - architecture\r\n",
            "  - \"a, b\"\r\n",
            "  - \"status:open\"\r\n",
            "  - \"설계 \\\"초안\\\"\"\r\n",
            "  - 2026\r\n",
            "created_at: 1752768900\r\n",
            "---\r\n",
            "Line 1\r\n",
            "Line 2\r\n",
        );

        let doc = LocalMarkdownDocumentStore::parse_markdown("manual-edit-01", block_md)
            .expect("parse YAML 1.2 block sequence with CRLF and BOM");
        assert_eq!(doc.id, "manual-edit-01");
        assert_eq!(doc.title, "Manual Edit: Tag & CRLF Test");
        assert_eq!(doc.source.class, SourceClass::UserExplicit);
        assert_eq!(doc.source.source_type, SourceType::Wiki);
        assert!((doc.authority - 1.0).abs() < f64::EPSILON);
        assert_eq!(
            doc.tags,
            vec![
                "architecture",
                "a, b",
                "status:open",
                "설계 \"초안\"",
                "2026"
            ]
        );
        assert_eq!(doc.created_at, 1_752_768_900);
        assert_eq!(doc.content, "Line 1\nLine 2");

        // 2. Inline flow sequence with commas inside quoted strings
        let inline_md = concat!(
            "---\n",
            "id: \"inline-01\"\n",
            "title: \"Inline Tags\"\n",
            "tags: [\"a, b\", 'c:d', \"plain\"]\n",
            "---\n",
            "Body text.\n",
        );
        let inline_doc = LocalMarkdownDocumentStore::parse_markdown("inline-01", inline_md)
            .expect("parse inline YAML flow sequence with quoted commas");
        assert_eq!(inline_doc.tags, vec!["a, b", "c:d", "plain"]);

        // 3. Round-trip tags containing commas, colons, and quotes through render_markdown -> parse_markdown
        let rendered = LocalMarkdownDocumentStore::render_markdown(&doc);
        let reparsed = LocalMarkdownDocumentStore::parse_markdown("manual-edit-01", &rendered)
            .expect("reparse rendered markdown");
        assert_eq!(reparsed, doc);
    }

    #[test]
    fn test_yaml12_edge_cases_and_malformed_frontmatter() {
        // Closing delimiter at EOF without trailing body
        let eof_md = "---\ntitle: \"Meta Only\"\ntags:\n  - solo\n---";
        let eof_doc = LocalMarkdownDocumentStore::parse_markdown("meta-only", eof_md)
            .expect("parse frontmatter closing at EOF");
        assert_eq!(eof_doc.title, "Meta Only");
        assert_eq!(eof_doc.tags, vec!["solo"]);
        assert_eq!(eof_doc.content, "");

        // Empty frontmatter block
        let empty_fm = "---\n---\nJust body.\n";
        let empty_doc = LocalMarkdownDocumentStore::parse_markdown("empty-fm", empty_fm)
            .expect("parse empty frontmatter");
        assert_eq!(empty_doc.id, "empty-fm");
        assert_eq!(empty_doc.tags, Vec::<String>::new());
        assert_eq!(empty_doc.content, "Just body.");

        // Malformed YAML syntax returns InternalError cleanly without panicking
        let bad_yaml = "---\ntags: [unclosed\n---\nBody\n";
        assert!(matches!(
            LocalMarkdownDocumentStore::parse_markdown("bad-yaml", bad_yaml),
            Err(OmkError::InternalError(_))
        ));

        // Non-mapping root YAML returns InternalError cleanly
        let seq_root = "---\n- not-a-mapping\n---\nBody\n";
        assert!(matches!(
            LocalMarkdownDocumentStore::parse_markdown("seq-root", seq_root),
            Err(OmkError::InternalError(_))
        ));
    }
}
