set windows-shell := ["cmd.exe", "/c"]

# Run the local tests. Use 0 to run Python tests in the main process.
test workers="auto": (test-python workers) test-rust

# Import the installed wheel even if a local extension exists in the checkout.
test-python workers="auto":
    uv run --locked --no-editable --all-extras python -P -m pytest -n {{workers}} --dist loadfile test --ignore=test/test_public_symbols.py
    uv run --locked --no-editable --all-extras python -P -m pytest -n 0 test/test_public_symbols.py

test-rust:
    cargo test --locked --workspace --exclude middy-python
    uv run --locked --no-editable --all-extras python scripts/test_rust_bindings.py
