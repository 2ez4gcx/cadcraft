# Test runs on this fork

This branch holds one workflow, `Fork run`, and its script. It has no application code. The project itself is at [storytold/cadcraft](https://github.com/storytold/cadcraft).

The workflow is started by hand (Actions, `Fork run`, `Run workflow`) and tests one commit of this fork or of an open pull request:

- `tests`: formatting, clippy and the tests of the named crates, on Linux or Windows;
- `red`: the named tests must pass at head and fail on the old code (the merge base with the test files of the change). Tests inside a changed source file go back with it, so they cannot be tried this way;
- `mutants`: [cargo-mutants](https://mutants.rs) on the lines a change touches, split over several jobs.

It has read access only and uses no secrets. The code under test runs in the same job as the script and can write the build cache, so a green run of a change from someone else is a help for a review, not a proof against tampering.
