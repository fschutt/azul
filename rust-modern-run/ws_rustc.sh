#!/usr/bin/env bash
# RUSTC_WORKSPACE_WRAPPER: cargo calls it as `ws_rustc.sh <rustc> <args...>` for the workspace members only.
# It adds the edition 2024 migration lints as warnings, so one `cargo check` lists every site that would change.
exec "$@" -W rust-2024-compatibility
