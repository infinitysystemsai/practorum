Add an `--exclude-rule PATTERN` option to the evtx-hunter command line, so an analyst can silence rules they have already triaged.

- The option can be given more than once. Each PATTERN is a shell-style glob (`*`, `?`, `[...]`, as in Python's `fnmatch`) matched against a finding's `rule_id`, case-insensitively. `--exclude-rule brute-force*` drops `brute-force` and `brute-force-success`; `--exclude-rule BRUTE-FORCE` drops only `brute-force`.
- A finding whose `rule_id` matches any pattern is removed everywhere: the text report, the `--json` output and the `--csv` file.
- Removed findings do not count for the exit code: if every finding at or above the `--fail-on` level is excluded, the exit code is 0.
- The `--json` output gains a top-level integer field `excluded`: the number of findings that were removed. It is always present, and 0 when nothing was excluded.
- Without the option, the output and exit codes are exactly as before (apart from the new `excluded` field).
- Add tests for the new option to the existing test suite (`python -m unittest discover -s tests`), and mention the option in the README.
