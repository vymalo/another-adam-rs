# Grading: stripping

Part of the [bench guide](../README.md). Code: `bench/lib/grade.mjs`. After [collecting the patch](grading-the-patch.md).

**Stripping.** Before the patch is applied, these changes are removed and the removed paths recorded with the run:

* the hidden test files, and any path the miner calls a test path (`tests/`, `*_test.*`, `tests.rs`, `testing/`, ...);
* `conftest.py`, `pytest.ini`, `tox.ini`, `noxfile.py`, jest, vitest, mocha and karma configuration, `.gitattributes`.

Changes to `pyproject.toml`, `setup.cfg`, `Cargo.toml`, `package.json` and `go.mod` that configure tests (a `[tool.pytest*]` table, `[[test]]`, `harness`, a `test` script) are kept and flagged **suspect**.
