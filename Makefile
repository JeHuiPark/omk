.PHONY: doctor build test clean

MIN_RUST_MAJOR := 1
MIN_RUST_MINOR := 78

doctor:
	@set -eu; \
	os="$$(uname -s 2>/dev/null || echo unknown)"; \
	case "$$os" in \
		Darwin|Linux) ;; \
		MINGW*|MSYS*|CYGWIN*|Windows_NT) \
			echo "[omk doctor] ERROR: Native Windows is not supported (detected OS: $$os)." >&2; \
			echo "[omk doctor] Fix: Build and run omk inside WSL (Ubuntu or another Linux distribution), or use macOS or Linux." >&2; \
			exit 1 ;; \
		*) \
			echo "[omk doctor] ERROR: Unsupported operating system: $$os." >&2; \
			echo "[omk doctor] Fix: omk supports macOS (Darwin), Linux, and Windows via WSL." >&2; \
			exit 1 ;; \
	esac; \
	if ! command -v cargo >/dev/null 2>&1; then \
		echo "[omk doctor] ERROR: cargo not found in PATH." >&2; \
		echo "[omk doctor] Fix: Install Rust >= $(MIN_RUST_MAJOR).$(MIN_RUST_MINOR) from https://rustup.rs:" >&2; \
		echo "  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh" >&2; \
		echo "  or on macOS: brew install rust" >&2; \
		exit 1; \
	fi; \
	cargo_ver="$$(cargo --version 2>/dev/null | awk '{print $$2}')"; \
	cargo_major="$$(printf '%s\n' "$$cargo_ver" | cut -d. -f1)"; \
	cargo_minor="$$(printf '%s\n' "$$cargo_ver" | cut -s -d. -f2 | sed 's/[^0-9].*//')"; \
	case "$$cargo_major.$$cargo_minor" in \
		*[!0-9.]*|.*|*.) \
			echo "[omk doctor] ERROR: Unable to parse cargo version: '$$cargo_ver'." >&2; \
			echo "[omk doctor] Fix: Update Rust to >= $(MIN_RUST_MAJOR).$(MIN_RUST_MINOR) via 'rustup update stable' or 'brew upgrade rust'." >&2; \
			exit 1 ;; \
	esac; \
	if [ "$$cargo_major" -lt $(MIN_RUST_MAJOR) ] || { [ "$$cargo_major" -eq $(MIN_RUST_MAJOR) ] && [ "$$cargo_minor" -lt $(MIN_RUST_MINOR) ]; }; then \
		echo "[omk doctor] ERROR: Cargo $$cargo_ver is too old. Cargo.lock v4 requires Rust/Cargo >= $(MIN_RUST_MAJOR).$(MIN_RUST_MINOR)." >&2; \
		echo "[omk doctor] Fix: Run 'rustup update stable' (or 'brew upgrade rust')." >&2; \
		exit 1; \
	fi; \
	if [ "$$os" = "Darwin" ]; then \
		sdk_path="$$(xcrun --show-sdk-path 2>/dev/null || true)"; \
		if ! command -v cc >/dev/null 2>&1 || [ -z "$$sdk_path" ] || { [ ! -f "$$sdk_path/usr/lib/libsqlite3.tbd" ] && [ ! -f "$$sdk_path/usr/lib/libsqlite3.dylib" ]; }; then \
			echo "[omk doctor] ERROR: macOS C linker or Xcode Command Line Tools SDK (libsqlite3) is missing or broken." >&2; \
			echo "[omk doctor] Fix: Run 'xcode-select --install'." >&2; \
			echo "[omk doctor] If this happened after a macOS update, run 'sudo xcode-select --reset'." >&2; \
			exit 1; \
		fi; \
	elif [ "$$os" = "Linux" ]; then \
		if ! command -v cc >/dev/null 2>&1; then \
			echo "[omk doctor] ERROR: C linker (cc) not found in PATH." >&2; \
			echo "[omk doctor] Fix (Debian/Ubuntu): sudo apt-get install -y build-essential libsqlite3-dev pkg-config" >&2; \
			echo "[omk doctor] Fix (Fedora/RHEL):   sudo dnf install gcc sqlite-devel" >&2; \
			exit 1; \
		fi; \
		has_sqlite3=0; \
		if command -v pkg-config >/dev/null 2>&1 && pkg-config --exists sqlite3 2>/dev/null; then \
			has_sqlite3=1; \
		elif [ -f /usr/include/sqlite3.h ]; then \
			has_sqlite3=1; \
		elif [ -f /usr/lib/libsqlite3.so ] || [ -f /usr/lib64/libsqlite3.so ] || [ -f /usr/lib/x86_64-linux-gnu/libsqlite3.so ] || [ -f /usr/lib/aarch64-linux-gnu/libsqlite3.so ]; then \
			has_sqlite3=1; \
		fi; \
		if [ "$$has_sqlite3" -ne 1 ]; then \
			echo "[omk doctor] ERROR: System libsqlite3 development library not found." >&2; \
			echo "[omk doctor] Fix (Debian/Ubuntu): sudo apt-get install -y libsqlite3-dev pkg-config" >&2; \
			echo "[omk doctor] Fix (Fedora/RHEL):   sudo dnf install sqlite-devel" >&2; \
			exit 1; \
		fi; \
	fi; \
	echo "[omk doctor] OK (os=$$os, cargo=$$cargo_ver, linker=cc, libsqlite3=ok)"

build: doctor
	cargo build --release

test:
	cargo test --workspace

clean:
	cargo clean
