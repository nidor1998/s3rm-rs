# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- [Breaking change] Only the options in the following sections of `--help` are now read from environment variables:
  AWS Configuration, Performance, Tracing/Logging, Retry Options and Timeout Options (except `--batch-size`, which has
  not been read since v1.9.0, `--aws-config-file` / `--aws-shared-credentials-file` and `--aws-max-attempts`). A variable set for an
  unrelated purpose could silently change what s3rm deletes, or run a Lua script. Set the other options on the command
  line instead.
    - If a variable that limited the deletion (`KEEP_LATEST_ONLY`, `MAX_DELETE`, `WARN_AS_ERROR` or `FILTER_*`,
      e.g. `FILTER_EXCLUDE_REGEX`) is still set and its option is not specified, s3rm now exits with an error, because it
      would otherwise delete more objects than before. Specify the option on the command line, or unset the variable.
      This also applies to `DRY_RUN` and `IF_MATCH`, which have been ignored since v1.9.0.
    - The variables of the remaining options are now ignored without a warning. Check your environment before updating.
    - The options in the following sections are no longer read from environment variables: General, Filtering, Lua
      scripting support, Advanced and Dangerous.
    - `RUST_LOG` and the environment variables of the AWS SDK (e.g. `AWS_PROFILE`) are not affected, except
      `AWS_MAX_ATTEMPTS`, which is now ignored without an error, because it is often set for other tools. Use
      `--aws-max-attempts` instead; otherwise the default (10) is used.
    - `AWS_CONFIG_FILE` / `AWS_SHARED_CREDENTIALS_FILE` are no longer read into `--aws-config-file` /
      `--aws-shared-credentials-file`. The AWS SDK still reads them, as the AWS CLI does: `~` is expanded, and a
      missing file is ignored, but s3rm logs a warning. Before, with `--target-profile`, s3rm read the path as is and
      failed if the file did not exist.

### Fixed

- Fixed `--aws-config-file` / `--aws-shared-credentials-file` being ignored without `--target-profile`. The endpoint
  URL, the region and the credentials were silently read from the default files (`~/.aws/config`,
  `~/.aws/credentials`) instead, so s3rm could delete objects in a different storage than intended. The custom files
  are now read with any credential, as `AWS_CONFIG_FILE` / `AWS_SHARED_CREDENTIALS_FILE` are: without a profile, the
  profile in `AWS_PROFILE` (otherwise `default`) is used. If you pass these options without a profile, check the
  `default` profile of the custom files before updating. A specified file that does not exist is now an error without
  a profile as well. If `AWS_PROFILE` names a profile that `--aws-config-file` does not define, s3rm exits with an
  error, because the file would have no effect.

## [1.9.0] - 2026-12-21

This release contains a breaking change: `--dry-run`, `--force`, `--batch-size`, and `--if-match` are no longer read
from environment variables.

### Security

- Updated `serde_json` to `v1.0.157` to address
  [RUSTSEC-2026-0649](https://rustsec.org/advisories/RUSTSEC-2026-0649). The flaw is in deserializing `RawValue`,
  which s3rm does not use (the `raw_value` feature is not enabled), so s3rm was not affected
- Updated the transitive `ecdsa` dependency to `v0.17.1` to address
  [RUSTSEC-2026-0675](https://rustsec.org/advisories/RUSTSEC-2026-0675) (since withdrawn). The flaw affects only
  P-521 signing, while the AWS SDK uses `ecdsa` with P-256 for SigV4a, so s3rm was not affected

### Added

- An access point for directory buckets (Amazon S3 Express One Zone) can now be specified by its ARN
  (e.g. `s3://arn:aws:s3express:ap-northeast-1:000000000000:accesspoint/my-access-point--apne1-az4--xa-s3/prefix`).
  The AWS SDK does not accept this ARN as a bucket name, so s3rm uses only the access point name of the ARN; the
  region is taken from the usual configuration (e.g. `--target-region`). An `s3express` ARN that is not an access
  point whose name ends with `--xa-s3` is rejected as an invalid target. `S3Target::parse` in the library accepts
  the same ARN
- Path-style addressing is now also enabled by `addressing_style = path` in the nested `s3` settings of the AWS config
  file (`s3 =` followed by an indented `addressing_style = path`), as the AWS CLI does, so `--target-force-path-style` is no longer needed with such a profile. The setting is read from the profile
  specified by `--target-profile`, otherwise from the profile the AWS SDK uses (`AWS_PROFILE` or `default`). It is
  ignored with `--target-accelerate` and for a bucket given as an ARN, where path-style addressing cannot be used

### Fixed

- Access points for directory buckets (names ending in `--xa-s3`) are now treated as Express One Zone, like the
  directory bucket itself (`--x-s3`). Previously such a target was handled as a general purpose bucket: parallel listing
  stayed enabled, the batch size was not set to 1, and `--delete-all-versions` called `GetBucketVersioning`, which
  directory buckets do not support
- Fixed `--target-profile` being used only for the credentials and the region. The other settings of the profile, such
  as `endpoint_url` in the `[services ...]` section the profile refers to, were read from the default profile, so a
  profile for an S3-compatible storage did not work without `--target-endpoint-url`. The other SDK settings of the
  specified profile (e.g. `use_fips_endpoint`, `use_dualstack_endpoint`) now take effect as well

### Changed

- [Breaking change] `--dry-run`, `--force`, `--batch-size`, and `--if-match` no longer read their values from the
  `DRY_RUN`, `FORCE`, `BATCH_SIZE`, and `IF_MATCH` environment variables. These generic variable names could be set by a
  shell, a CI system, or another tool for an unrelated purpose and unintentionally change what s3rm does (for example,
  `FORCE=true` skipped the confirmation prompt). These options are now set only on the command line
- With `--target-profile` and only one of `--aws-config-file` and `--aws-shared-credentials-file`, the default location
  of the other file (e.g. `~/.aws/credentials`) is now read as well, as s3sync does. Previously only the specified file
  was used
- aws-sdk-s3 `v1.163.0 -> v1.166.0`
- Updated other dependencies

## [1.8.0] - 2026-12-06

Bug-fix release. We've identified bugs in Fable 5.2 and fixed all major ones. This release contains a breaking change
to the values a Lua `filter()` (`--filter-callback-lua-script`) may return.

### Fixed

- Batch deletion no longer issues `DeleteObject` fallback retries, or waits out the retry interval, after the pipeline
  has been cancelled (Ctrl+C, `--max-delete`, or a fatal error in another worker). Objects whose fallback was cancelled
  are reported as failed with the error from the `DeleteObjects` response. A fallback request that is in flight when the
  pipeline is cancelled is waited for at most 1 second and then abandoned (S3 may still carry it out), so that the
  deletions the `DeleteObjects` response had already confirmed are still reported
- `DeletionPipeline::run()` now waits until every stage has recorded its result. Previously `has_error()` could still be
  `false`, and the `PIPELINE_ERROR` event could be skipped, immediately after a stage had failed. Once the pipeline has
  been cancelled the wait is limited to 3 seconds (longer while a delete worker is still reporting, see below, or for up
  to 3 more seconds if one has not yet reached a point where it can stop): a stage still running after that (for example
  a listing request in retry backoff, a stalled `DeleteObjects` request, or a blocked filter or event callback) is
  aborted and its result is discarded, while a stage that finished on its own in the meantime still has its result
  recorded. `run()` then waits up to another 3 seconds for the aborted stages to stop, so nothing is recorded and no
  event is fired after it has returned. The one exception is a callback that blocks its thread for longer than that: it
  cannot be interrupted and runs on until it returns. `run()` does not wait for it, and because such a callback keeps
  the event callback locked, `PIPELINE_ERROR`, `DELETE_CANCEL`, `PIPELINE_END` and `STATS_REPORT` are dropped if they
  cannot be delivered within a further 3 seconds
  - A delete worker that has already received the result of its request is not aborted while it reports that result
    (log, statistics, `DELETE_COMPLETE` / `DELETE_FAILED` events), even if that takes longer than 3 seconds for a large
    batch with a slow event callback. It is aborted only once no delete worker has reported anything for 3 seconds
  - A run in which a stage had to be aborted now sets the warning flag (`has_warning()`, promoted to an error with
    `--warn-as-error`), because its statistics and events may be incomplete: an S3 request that is aborted may still be
    carried out by S3. The exit code after Ctrl+C is still `130`. Objects of a `DeleteObjects` request that had not
    returned 3 seconds after the cancellation (including one being retried by the SDK), or whose reporting was cut short
    by a blocked callback, can be deleted without being counted in the statistics
- `--json-tracing` can now be combined with `--dry-run`. It used to require `--force`, which conflicts with `--dry-run`,
  so a dry run with JSON logs was impossible. `--json-tracing` alone is still rejected

### Changed

- [Breaking change] A Lua `filter()` must now return a boolean (or `nil`). Lua treats every value except `nil` and
  `false` as true, so a script that returned `0` or `"false"` to mean "keep" used to delete the object. Any other return
  value is now an error that stops the pipeline with exit code `1`. `nil` (including a missing `return`) keeps the
  object, as before. Scripts that rely on Lua truthiness must be updated, for example
  `return string.find(obj.key, "%.tmp$")` becomes `return string.find(obj.key, "%.tmp$") ~= nil`. The return value is
  only known when the script runs, so objects selected before the first non-boolean return value may already have been
  deleted when the run stops. Check an updated script with `--dry-run` first
- aws-sdk-s3 `v1.161.0 -> v1.163.0`
- Updated other dependencies

## [1.7.2] - 2026-11-28

Dependency update.

### Changed

- aws-sdk-s3 `v1.161.0` (unchanged)
- Updated other dependencies

## [1.7.1] - 2026-11-28

### Fixed

- `DeleteObjects` responses are now reconciled against the submitted objects. A single-object fallback retry
  always uses a submitted object's own key, version ID and ETag, so a malformed response from an S3-compatible
  store can no longer cause a delete of a key that was not selected, and a retry for a versioned object no longer
  falls back to an unversioned delete when the error entry omits `VersionId`
- Error entries without a key (or with an empty key) are no longer retried or reported under a placeholder key.
  They are attributed to the submitted objects the response does not mention when that is unambiguous (and then
  retried or recorded by those objects' identity), and otherwise logged and ignored. Entries naming a key that was
  not submitted are logged and ignored
- `Config::default()` and `Config::for_target()` now set `target_client_config` to `ClientConfig::default()`, so
  a library pipeline built from them has an S3 client
- README: the `--dry-run` example no longer combines `--dry-run` with `--force`, which is rejected
- A target with `?` or `#` directly after the bucket name (e.g. `s3://bucket?x`) is now rejected with an argument
  error. Previously, these characters were passed to S3 as part of the bucket name, and the request failed at run
  time. `?` and `#` after the first `/` are still part of the prefix (e.g. `s3://bucket/data#old/`), because any
  UTF-8 string is a valid S3 key. The prefix is used exactly as given: percent escapes are not decoded, and `.` /
  `..` segments are not collapsed. `S3Target::parse` in the library API rejects such a bucket name as well.

### Changed

- A submitted object whose outcome a `DeleteObjects` response does not determine (not mentioned, or mentioned only
  ambiguously or contradictorily) is now recorded as a failure with error code `NotReported` (DeleteError stat,
  `DELETE_FAILED` event, exit code 3) instead of being silently treated as processed. S3-compatible stores that
  omit `Deleted` entries from their responses are affected
- When several `DeleteObjects` errors with different codes cannot be told apart, the affected objects are recorded
  as failed with error code `Ambiguous` (the message lists the codes) and are not retried
- Library API: `Config::default()` now sets `target_client_config` to `ClientConfig::default()` instead of `None`,
  so storage creation builds an S3 client from the standard AWS environment/config chain
- Documented that size suffixes are case-sensitive in the help text of `--filter-smaller-size`,
  `--filter-larger-size`, and `--lua-vm-memory-limit`, and in a new `Size suffixes` section of `README.md`. A suffix
  ending in a lowercase `b` means bits, not bytes (e.g. `8mb` is 1MB). The behavior is unchanged.
- MSRV `1.99.0 -> 1.100.0`

## [1.7.0] - 2026-11-22

Update for the end of life (EOL) of the `chrono` crate and Lua 5.4. This release contains breaking changes to
`--filter-mtime-before` / `--filter-mtime-after` parsing, the embedded Lua engine, and the library API.

### Security

- Replaced the unmaintained `chrono` crate with `time`
  ([RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543))
- Updated `libz-sys` to `v1.1.33` to address
  [RUSTSEC-2026-0544](https://rustsec.org/advisories/RUSTSEC-2026-0544)

### Changed

- [Breaking change] `--filter-mtime-before` and `--filter-mtime-after` (and their environment variables) now accept
  only strict RFC 3339 timestamps. Inputs that were previously accepted, such as an offset without a colon
  (`2023-02-19T12:00:00+0900`), a ` UTC` suffix (`2023-02-19T12:00:00 UTC`) or leading whitespace, are now rejected
  with an argument error. A leap second (`:60`) is accepted only at 23:59 on the last day of a month and is treated as
  `23:59:59.999999999`; elsewhere it is rejected. Standard RFC 3339 timestamps such as `2023-02-19T12:00:00Z` and
  `2023-02-19T12:00:00+09:00` work as before
- [Breaking change] Library API: `FilterConfig::before_time` / `FilterConfig::after_time` and
  `CLIArgs::filter_mtime_before` / `CLIArgs::filter_mtime_after` are now `Option<time::OffsetDateTime>` instead of
  `Option<chrono::DateTime<chrono::Utc>>`
- [Breaking change] The embedded Lua engine is now Lua 5.5 (previously Lua 5.4, which has reached end of life). Lua 5.5
  is not fully compatible with Lua 5.4 (for example, `for` loop control variables are now read-only), so existing
  `--filter-callback-lua-script` / `--event-callback-lua-script` scripts may need to be updated
- aws-sdk-s3 `v1.157.0 -> v1.161.0`
- MSRV `1.94.1 -> 1.99.0`
- Updated other dependencies

## [1.6.6] - 2026-11-14

Security and dependency update.

### Security

- Address RUSTSEC-2026-0382 (CVE-2026-111943) in the transitive `rustls-webpki` dependency, which verifies the
  certificates S3 endpoints present over TLS. Affected versions could accept certificate chains containing distrusted
  emSign intermediates whose private keys are now publicly known, so a network attacker holding one could impersonate an
  endpoint when the configured trust anchors allow such a path. `rustls-webpki` is now `v0.103.16`, which rejects these
  intermediates
- Address RUSTSEC-2026-0385 in `ctutils` and RUSTSEC-2026-0387 in `crypto-bigint`, both pulled in by the AWS SDK's
  request signing (`aws-sigv4`). Operations meant to run in constant time could branch on secret values, a potential
  timing side channel. `aws-sigv4` is now `v1.6.4`, which moves to the patched `crypto-bigint` `v0.7` line, and
  `ctutils` is now `v0.4.8`
- Address RUSTSEC-2026-0386 in `tokio`, whose `AsyncFd` constructors violated I/O safety and could lead to a
  use-after-free. s3rm does not use `AsyncFd` itself; `tokio` is updated to `v1.54.1` regardless
- Address RUSTSEC-2026-0418 (GHSA-8p3x-q3q3-q3v5) in `libz-sys`, a build-time dependency (via `shadow-rs`). Its build
  script printed the full build environment, including any secrets in it, into the `target/` directory, where it could
  be exposed through shared CI caches. This affects only building s3rm from source (e.g. `cargo install`), not the
  released binaries' behavior. `libz-sys` is now `v1.1.32`
- Drop the unmaintained `pin-utils` crate (RUSTSEC-2026-0441) from the dependency tree, following the AWS SDK's own
  removal of it in `aws-smithy-runtime` `v1.16.2`

### Changed

- aws-sdk-s3 `v1.152.0 -> v1.157.0`
- Updated other dependencies

## [1.6.5] - 2026-10-17

Monthly update.

### Security

- Address RUSTSEC-2026-0349 (GHSA-w44r-93j7-qv28) in the transitive `rustls` dependency, which provides the TLS stack
  for the AWS SDK's connections to S3. `rustls` remembered the key-exchange group chosen in an unauthenticated
  `ServerHello` and reused that choice for later connections to the same server name, so a network attacker could
  silently downgrade subsequent handshakes from the hybrid post-quantum `X25519MLKEM768` exchange to classical X25519.
  There is no key compromise or authentication bypass; the impact is loss of post-quantum confidentiality for affected
  connections ("harvest now, decrypt later"). `rustls` is now `v0.23.46`, the first patched release

### Changed

- aws-sdk-s3 `v1.146.1 -> v1.152.0`
- Updated other dependencies

## [1.6.4] - 2026-09-22

Documentation update.

### Changed

- S3-compatible (non-AWS) storage moves from **deprecated, as-is** to **best-effort** support in the documentation.
  Amazon S3 (including S3 Express One Zone) remains the primary target and the only platform in the release test
  matrix, but `--target-endpoint-url` and `--target-force-path-style` are no longer described as deprecated, and bug
  reports and questions about S3-compatible services are now welcome — handled on a best-effort basis, at lower
  priority than Amazon S3 issues and with no guarantee of a fix. The README now calls out the areas most likely to
  differ between services: conditional deletion (`--if-match`), batch deletion via `DeleteObjects`, and object-version
  and delete-marker handling. Documentation only — behavior against non-AWS backends is unchanged.
- Removed the README "Non-Goals" section. The sibling-tool pointers it carried (s3sync, s3util, s3ls, and the AWS CLI)
  are now part of "Scope", which continues to state that s3rm is a deletion-only tool and is not a drop-in replacement
  for any other S3 client.
- Replaced the "minimal maintenance" note in "Contributing" with an explicit dependency update policy: the AWS SDK for
  Rust and the other dependencies are updated on a roughly monthly cadence, and sooner when a security advisory
  requires it. New SDK features, API additions, and client settings are adopted only when they matter for correctness,
  safety, or the existing feature set; critical bug fixes are applied on a best-effort basis.

## [1.6.3] - 2026-09-19

Monthly update.

### Security

- Address RUSTSEC-2026-0285 in the transitive `rustls` dependency, which provides the TLS stack for the AWS SDK's
  connections to S3. `rustls` accepted TLS 1.3 handshake messages sent at the wrong encryption level when they followed
  a key-changing message in the same record (for example, a plaintext `EncryptedExtensions` packed into the same record
  as the `ServerHello`) instead of terminating the connection as RFC 8446 requires. The handshake transcript is still
  authenticated, so a network-position attacker cannot use this to alter or complete a handshake, but a peer could send
  handshake messages in plaintext that should have been encrypted without rustls rejecting the connection. `rustls` is
  now `v0.23.45` (patched in `v0.23.45`)

### Changed

- aws-sdk-s3 `v1.143.0 -> v1.146.1`
- Updated other dependencies

## [1.6.2] - 2026-08-21

Monthly update.

### Security

- Address RUSTSEC-2026-0258 in the transitive `h2` dependency, which is used by hyper for the HTTP/2 connections the
  AWS SDK makes to S3. `h2` accepted and queued empty HTTP/2 DATA frames without limit, so a malicious or faulty
  endpoint could drive unbounded memory growth, or a panic on length overflow, in a long-running deletion. `h2` is now
  `v0.4.18` (patched in `v0.4.16`)

### Changed

- aws-sdk-s3 `v1.140.0 -> v1.143.0`
- Updated other dependencies

## [1.6.1] - 2026-08-08

### Fixed

- Command line validation error messages (e.g. `error: --rate-limit-objects (100) must be greater than or equal to
  --batch-size (500).`) now end with a newline. Previously the message was printed without a trailing newline, so the
  next shell prompt appeared on the same line.

## [1.6.0] - 2026-08-06

### Fixed

- [Breaking change] A deletion interrupted by Ctrl+C (SIGINT) now exits with code 130 (128 + SIGINT, the conventional
  shell encoding for termination by signal) instead of 0. Previously an interrupted deletion was indistinguishable
  from a successful one by its exit code; scripts that test the exit status should treat 130 as user interruption
  rather than success.

## [1.5.2] - 2026-08-02

### Fixed

- Generating shell completions into a closed pipe (`s3rm --auto-complete-shell bash | head 1`) panicked inside
  clap_complete with `failed to write completion file: ... Broken pipe`. `head` treats `1` as a file name, fails to
  open it, and exits without reading its input at all, so the pipe is already closed when s3rm prints the script —
  and any consumer that stops reading before the output ends does the same (`head -1` when the output is larger than
  the pipe buffer, `grep -q`, a pager closed early). The completion script is now rendered to an in-memory buffer and
  written pipe-safely: a closed pipe is treated as the normal end of a pipeline and the command exits 0 — note that
  under `set -o pipefail` such pipelines now succeed where the panic previously failed them. Any other stdout write
  failure (e.g. disk full on a redirect) now exits 1 with an error message instead of panicking.
- The blank spacing line printed to stderr after the final deletion summary panicked when stderr was a closed pipe
  (e.g. `s3rm -f ... 2>&1 | head -1`): the deletion itself had already completed, but the process died with exit
  code 101 (abnormal termination) instead of reporting the pipeline result. The `Deletion cancelled.` notice and the
  example `UserDefinedEventCallback` event lines had the same defect. All of them are now written best-effort,
  matching the tracing output, which already ignored a closed stderr.

## [1.5.1] - 2026-07-26

Dependency update.

### Changed

- aws-sdk-s3 `v1.138.1 -> v1.140.0`
- Updated other dependencies

## [1.5.0] - 2026-07-25

### Changed

- [Breaking change] The positional target argument no longer reads its value from the TARGET environment variable. This
  generic variable name could unintentionally override the command line arguments

## [1.4.0] - 2026-07-20

Monthly update.

### Security

- `--help` no longer prints the values of credential environment variables. `--target-access-key`,
  `--target-secret-access-key`, and `--target-session-token` are now marked `hide_env_values`, so a secret supplied via
  the environment-variable form is no longer echoed in help output (e.g. CI logs, terminal scrollback, or a pasted bug
  report)

### Changed

- Delete markers are now excluded from deletion by the size filters (`--filter-smaller-size`, `--filter-larger-size`)
  and the content-type/metadata/tag filters. A delete marker has no size, content type, metadata, or tags, and deleting
  a *latest* delete marker resurrects the object it hides — which an attribute-scoped run never intends. A full purge (
  `--delete-all-versions` with no such filter) and `--filter-delete-marker-only` still delete markers. Accordingly,
  `--filter-delete-marker-only` now conflicts with the size/content-type/metadata/tag filters (that combination selected
  nothing); modification-time and key-regex filters still apply to markers

### Fixed

- Versioning-suspended buckets are now treated as versioned. A suspended bucket still retains all of its historical
  versions and delete markers, so `--delete-all-versions` now permanently removes them instead of degrading to
  versionless deletes (which merely added null delete markers and left the old versions billed and intact).
  `--keep-latest-only` and `--filter-delete-marker-only` also no longer wrongly reject suspended buckets as "
  non-versioned"
- Delete markers no longer abort `--delete-all-versions` runs that use content-type/metadata/tag filters. `HeadObject`/
  `GetObjectTagging` on a delete-marker version returns HTTP 405, which previously cancelled the entire pipeline on the
  first marker. These filters now skip the API call for delete markers (which are excluded from deletion — see the
  marker-exclusion change above)

### Changed

- aws-sdk-s3 `v1.137.0 -> v1.138.1`
- MSRV `1.91.1 -> 1.94.1`
- Updated other dependencies

## [1.3.8] - 2026-06-27

Monthly update.

### Changed

- aws-sdk-s3 `v1.133.0 -> v1.137.0`
- Updated other dependencies

## [1.3.7] - 2026-05-25

Monthly update.

### Changed

- aws-sdk-s3 `v1.131.0 -> v1.133.0`
- Updated other dependencies

## [v1.3.6] - 2026-05-02

### Changed

- The deletion summary log message is now prefixed with `[dry-run]` when running in dry-run mode (`[dry-run] deletion summary`), making it easier to distinguish dry-run output from real deletions
- `--dry-run`/`-d` and `--force`/`-f` are now mutually exclusive at the CLI level. Dry-run never deletes anything, so combining it with `--force` was always redundant; clap now rejects the combination with a clear conflict error
- CD workflow now creates a draft GitHub release before the per-platform release jobs run, so all artifacts are uploaded to a single draft release rather than racing to create one

## [v1.3.5] - 2026-05-02

### Changed

- Strengthened the deletion confirmation prompt so users can see at a glance what they are about to delete:
  - When a prefix is specified: `All objects under prefix s3://bucket/foo will be deleted.`
  - When no prefix is specified: `ALL objects in bucket s3://bucket/ will be deleted (no prefix specified).`
  - In both cases the prompt now reminds the user: `If versioning is not enabled on the bucket, deleted objects cannot be recovered.`
- Update dependency: `clap_complete` 4.6.2→4.6.3
- Update transitive dependencies via `cargo update`: `rustls` 0.23.39→0.23.40, `wasm-bindgen` (and macros/shared) 0.2.118→0.2.120, `js-sys` 0.3.95→0.3.97, `idna_adapter` 1.2.1→1.2.2

## [v1.3.4] - 2026-04-27

### Changed

- Log messages and status output (such as `Deletion cancelled.`) are now sent to stderr, so stdout only contains shell-completion scripts. This makes it safe to redirect or pipe the generated completion output to a file
- Issue templates now ask users to check the README's `Scope` and `Non-Goals` sections before opening an issue

### Fixed

- Piping s3rm's output to commands like `head` or `tail` no longer prints stray "broken pipe" error messages

## [v1.3.3] - 2026-04-26

### Added

- README: `Scope` and `Non-Goals` sections clarifying that s3rm is a deletion-only tool, not a drop-in replacement for other S3 clients, and enumerating features that are explicitly out of scope

### Changed

- Update transitive dependencies via `cargo update`: `cc` 1.2.60→1.2.61, `crc-catalog` 2.4.0→2.5.0, `hybrid-array` 0.4.10→0.4.11, `rustls-pki-types` 1.14.0→1.14.1

### Removed

- Repository housekeeping: removed `.claude/` (Claude Code project config: agents, commands, hooks, skills), `.devcontainer/` (VS Code dev container), `steering/` (per-version planning/tasks docs), `docs/` (requirements, design, tech, structure, product, e2e test cases), and `CLAUDE.md` (project instructions)

## [v1.3.2] - 2026-04-24

### Added

- GitHub Artifact Attestations (SLSA build provenance) for all release tarballs via `actions/attest-build-provenance@v4`. Release artifacts can now be verified with `gh attestation verify <tar.gz> --owner nidor1998`
- Automated crates.io publishing in the release workflow (`publish-crates-io` job) using `rust-lang/crates-io-auth-action@v1` with OIDC trusted publishing

### Changed

- Updated vulnerability reporting policy in `SECURITY.md` to direct reports to GitHub's private "Report a vulnerability" feature (Security tab) instead of public issues
- Bump `softprops/action-gh-release` v2→v3 in the release workflow
- Release builds now pass `--locked` to `cargo build` so published tarballs are built against the exact versions recorded in `Cargo.lock`
- Update dependency: `fancy-regex` 0.17.0→0.18.0

## [v1.3.1] - 2026-04-24

### Security

- Eliminate the unpatched `rustls-webpki 0.101.7` (RUSTSEC-2026-0098, -0099, -0104) from the dependency graph. The TLS stack now uses only the patched `rustls 0.23` / `rustls-webpki 0.103.13`.

### Changed

- Library documentation: the crate-level rustdoc now states that the s3rm-rs library is intended for the same usage pattern as the s3rm CLI. If you need finer-grained control, use the AWS SDK for Rust or `aws-s3-transfer-manager-rs` directly. It also documents that each callback type is registered only once, and Lua scripting CLI arguments are disabled when custom callbacks are used.
- Update dependencies: `tokio` 1.51→1.52, `aws-config` 1.8.15→1.8.16, `aws-runtime` 1.7.2→1.7.3, `aws-sdk-s3` 1.129→1.131, `aws-smithy-runtime-api` 1.11.6→1.12, `aws-types` 1.3.14→1.3.15, `clap` 4.6.0→4.6.1, `bitflags` 2.11.0→2.11.1, `uuid` 1.23.0→1.23.1, `shadow-rs` 1.7.1→2.0.0, plus transitive updates

## [v1.3.0] - 2026-04-14

### Added

- `--filter-delete-marker-only` option to delete only delete markers while leaving all object versions intact (requires `--delete-all-versions`). Useful for "undeleting" objects by removing delete markers so underlying versions become visible again. Can be combined with other filters like `--filter-include-regex`
- E2E tests for delete-marker-only filtering across 8 scenarios (`tests/e2e_delete_marker_only.rs`)

### Changed

- Updated dependencies: `tokio` 1.50→1.51, `aws-sdk-s3` 1.127→1.129, `clap_complete` 4.6.0→4.6.2, `uuid` 1.22→1.23, plus 36 transitive dependency updates

## [v1.2.2] - 2026-03-22

### Changed

- Improved error messages during listing failures to include the full S3 path (e.g., `s3://bucket/prefix/`) for easier troubleshooting
- Internal refactoring of S3 listing logic with no changes to user-facing behavior

## [v1.2.1] - 2026-03-21

### Fixed

- Regex filters no longer panic on pathological patterns that hit backtracking limits; an error is reported instead
- Size filters (`--filter-larger-size` / `--filter-smaller-size`) now use correct unsigned comparison internally
- Improved error messages when individual object deletions fail — full error chain is now preserved in output

## [v1.2.0] - 2026-03-20

### Added

- `--lua-callback-timeout` option to set a per-invocation timeout (in milliseconds) for Lua filter and event callbacks. Defaults to 10,000 ms. Set to 0 to disable. Uses instruction-count-based hooks (`set_global_hook`) so the timeout works even if the Lua script enters an infinite loop without yielding
- E2E stress tests for concurrent stats accuracy, channel backpressure, and batch boundary correctness (`tests/e2e_stress.rs`)

### Changed

- Replace critical `unwrap()` calls with descriptive `expect()` messages across `types/mod.rs`, `stage.rs`, `deleter/mod.rs`, and `filters/mod.rs` for clearer panic diagnostics in production
- Enhance `deny.toml` cargo-deny configuration: add `[advisories]` (RustSec DB audit), `[bans]` (openssl-sys prohibition, duplicate crate detection), and `[sources]` (crates.io-only restriction)
- Handle `set_global_hook()` Result properly in Lua timeout callbacks — filter callbacks now propagate the error; event callbacks log a warning instead of silently ignoring failures
- Update dependencies: `clap` 4.5→4.6, `clap_complete` 4.5→4.6, `tracing-subscriber` 0.3.22→0.3.23, `shadow-rs` 1.7.0→1.7.1, `tempfile` 3.26→3.27, and transitive dependency updates
- Bump MSRV to 1.91.1
- Update AWS SDK dependencies: `aws-config` 1.8.14→1.8.15, `aws-runtime` 1.7.1→1.7.2, `aws-sdk-s3` 1.124.0→1.127.0, `aws-smithy-runtime-api` 1.11.5→1.11.6, `aws-smithy-types` 1.4.5→1.4.7, `aws-smithy-types-convert` 0.60.13→0.60.14, `aws-types` 1.3.13→1.3.14
- Update transitive dependencies: `aws-lc-rs` 1.16.1→1.16.2, `aws-lc-sys` 0.38.0→0.39.0, `zerocopy` 0.8.42→0.8.47, `winnow` 0.7.15→1.0.0
- Switch Dockerfile builder image from `debian:trixie` with manual rustup to `rust:1-trixie`
- Add `.dockerignore` for optimized Docker build context

## [v1.1.2] - 2026-03-06

### Security

- Upgrade `aws-lc-rs` 1.16.0→1.16.1 and `aws-lc-sys` 0.37.1→0.38.0 to address CVE-2026-3336

### Changed

- Update `tokio` 1.49→1.50, `rustls` 0.23.36→0.23.37, and other transitive dependencies

## [v1.1.1] - 2026-03-01

### Added

- Documentation link (`documentation` field) in Cargo.toml for docs.rs integration
- Expanded test coverage for S3 API error handling, rate limiting, deletion error classification, and pipeline failure scenarios

## [v1.1.0] - 2026-02-28

### Added

- `--keep-latest-only` option for version retention policies. Retains only the latest version of each object in versioned buckets and deletes all older versions. Requires `--delete-all-versions`. Can be combined with `--filter-include-regex` and `--filter-exclude-regex` to target specific keys.

### Changed

- `--if-match` and `--delete-all-versions` are now mutually exclusive. S3 does not support If-Match conditional headers when deleting by version ID.
- **Library API**: `S3Object::is_latest()` now returns `true` for non-versioned objects and when the field is absent from the S3 response. Previously returned `false` in both cases, which could lead to unintended deletions.
- Display "Deletion cancelled." message when the user declines the confirmation prompt. Previously, no feedback was shown when entering anything other than "yes".

## [v1.0.2] - 2026-02-27

### Added

- Unit tests for pipeline panic and error handling (lister panic, filter error/panic, delete worker error/panic)
- Unit tests for user-defined callback registration in CLI binary
- Unit tests for indicator refresh-interval code paths (moving average, progress text)
- Unit tests for RecordingMockStorage and BatchRecordingMockStorage in optimistic locking
- Unit tests for VersioningMockStorage in versioning properties
- Unit tests for MockStorage list methods in lister
- Unit tests for pipeline mock storages (ListingMockStorage, PartialFailureMockStorage, FailingListerStorage, NonRetryableFailureMockStorage)

### Fixed

- `GetObjectTaggingOutput` builder panics in mock storages due to missing required `tag_set` field

## [v1.0.1] - 2026-02-26

### Added

- Crates.io version, crates.io downloads, and GitHub downloads badges to README
- E2E test for prefix boundary respect on versioned buckets
- E2E test for parallel `list_object_versions` with multi-level nested prefixes
- Unit tests for `S3Object::new` and `S3Object::new_versioned` constructors
- E2E test for parallel version listing pagination within sub-prefixes
- Unit tests for untested MockStorage trait methods in lister, deleter, and filters modules (22 tests)

## [v1.0.0] - 2026-02-25

Initial release.
