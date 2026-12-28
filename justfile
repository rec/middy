set windows-shell := ["cmd.exe", "/c"]

# Run the local tests. Use 0 to run Python tests in the main process.
test workers="auto": (test-python workers) test-rust

# Build and test the host wheel on both Python versions, including PyPI installs.
check-release:
    uv run --locked --isolated --only-dev --python 3.13 python -P -m pytest -n 0 -sv test/release/artifacts.py test/release/installed.py --build-release --check-index

# Refresh the Python docstrings and Rust documentation macros.
docs:
    uv run --no-project --python 3.13 python scripts/generate_docs.py

check-docs:
    uv run --locked --no-editable --all-extras python -P -m pytest -n 0 test/test_api_docs.py test/test_guide_examples.py
    cargo test --locked -p middy --doc
    cargo test --locked -p middy-python --doc
    cargo doc --locked -p middy --no-deps

# Import the installed wheel even if a local extension exists in the checkout.
test-python workers="auto":
    uv run --locked --no-editable --all-extras python -P -m pytest -n {{workers}} --dist loadfile test --ignore=test/test_public_symbols.py
    uv run --locked --no-editable --all-extras python -P -m pytest -n 0 test/test_public_symbols.py

test-rust:
    cargo test --locked --workspace --exclude middy-python
    uv run --locked --no-editable --all-extras python scripts/test_rust_bindings.py
