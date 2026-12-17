# s3rm

[![License](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://opensource.org/licenses/Apache-2.0)
[![codecov](https://codecov.io/gh/nidor1998/s3rm-rs/graph/badge.svg?token=IS3LQZOYFT)](https://codecov.io/gh/nidor1998/s3rm-rs)

## Fast Amazon S3 object deletion tool

Delete thousands to millions of S3 objects using batch deletion and parallel workers. Built in Rust with safety features and configurable filtering.

### Demo

This demo shows Express One Zone deleting approximately 34,000 objects per second from a set of 100,000 objects, and deleting approximately 2,700 files per second from a set of 100,000 files with versioning enabled.

![demo](media/demo.webp)

## Table of contents

<details>
<summary>Click to expand to view table of contents</summary>

- [Overview](#overview)
    * [Why s3rm?](#why-s3rm)
    * [How it works](#how-it-works)
- [Features](#features)
    * [High performance](#high-performance)
    * [Powerful filtering](#powerful-filtering)
    * [S3 versioning](#s3-versioning)
    * [S3 Express One Zone support](#s3-express-one-zone-support)
    * [User-defined metadata filtering](#user-defined-metadata-filtering)
    * [Tagging filtering](#tagging-filtering)
    * [Safety first](#safety-first)
    * [Optimistic locking](#optimistic-locking)
    * [Robust retry logic](#robust-retry-logic)
    * [Low memory usage](#low-memory-usage)
    * [Rate limiting](#rate-limiting)
    * [Easy to use](#easy-to-use)
    * [Flexibility](#flexibility)
    * [Observability](#observability)
    * [Lua scripting support](#lua-scripting-support)
    * [User-defined filter callback](#user-defined-filter-callback)
    * [User-defined event callback](#user-defined-event-callback)
    * [Library-first design](#library-first-design)
- [Requirements](#requirements)
- [Installation](#installation)
    * [Pre-built binaries](#pre-built-binaries)
    * [Build from source](#build-from-source)
    * [As a Rust library](#as-a-rust-library)
- [Usage](#usage)
    * [Delete by prefix](#delete-by-prefix)
    * [Dry-run mode](#dry-run-mode)
    * [Force mode (skip confirmation)](#force-mode-skip-confirmation)
    * [Delete with regex filter](#delete-with-regex-filter)
    * [Delete by size](#delete-by-size)
    * [Delete by modified time](#delete-by-modified-time)
    * [Combined filters](#combined-filters)
    * [Delete all versions](#delete-all-versions)
    * [Keep only latest versions](#keep-only-latest-versions)
    * [Delete only delete markers](#delete-only-delete-markers)
    * [Set a deletion limit](#set-a-deletion-limit)
    * [Custom endpoint](#custom-endpoint)
    * [Specify credentials](#specify-credentials)
    * [Specify region](#specify-region)
- [Detailed information](#detailed-information)
    * [Pipeline architecture](#pipeline-architecture)
    * [Batch deletion detail](#batch-deletion-detail)
    * [Retry logic detail](#retry-logic-detail)
    * [Filtering order](#filtering-order)
    * [Confirmation prompt detail](#confirmation-prompt-detail)
    * [Dry-run mode detail](#dry-run-mode-detail)
    * [Versioning support detail](#versioning-support-detail)
    * [Optimistic locking detail](#optimistic-locking-detail)
    * [Memory usage detail](#memory-usage-detail)
    * [Parallel object listing](#parallel-object-listing)
    * [S3 Permissions](#s3-permissions)
    * [Lua VM](#lua-vm)
    * [Lua VM security](#lua-vm-security)
    * [Lua script error](#lua-script-error)
    * [Size suffixes](#size-suffixes)
    * [CLI process exit codes](#cli-process-exit-codes)
- [Advanced options](#advanced-options)
    * [--worker-size](#--worker-size)
    * [--batch-size](#--batch-size)
    * [--max-parallel-listings](#--max-parallel-listings)
    * [--max-parallel-listing-max-depth](#--max-parallel-listing-max-depth)
    * [--rate-limit-objects](#--rate-limit-objects)
    * [--filter-include-regex/--filter-exclude-regex](#--filter-include-regex--filter-exclude-regex)
    * [--if-match](#--if-match)
    * [--max-delete](#--max-delete)
    * [-v](#-v)
    * [--aws-sdk-tracing](#--aws-sdk-tracing)
    * [--auto-complete-shell](#--auto-complete-shell)
    * [--help](#--help)
- [All command line options](#all-command-line-options)
- [CI/CD Integration](#cicd-integration)
- [Library API](#library-api)
- [About testing](#about-testing)
- [Fully AI-generated (human-verified) software](#fully-ai-generated-human-verified-software)
    * [Quality verification (by AI self-assessment, v1.8.0)](#quality-verification-by-ai-self-assessment-v180)
    * [AI assessment of safety and correctness (by Claude, Anthropic)](#ai-assessment-of-safety-and-correctness-by-claude-anthropic)
    * [AI assessment of safety and correctness (by Codex)](#ai-assessment-of-safety-and-correctness-by-codex)
    * [AI assessment of safety and correctness (by Gemini)](#ai-assessment-of-safety-and-correctness-by-gemini)
- [Security assumptions](#security-assumptions)
- [Recommendation](#recommendation)
- [Scope](#scope)
- [License](#license)

</details>

## Overview

s3rm is a fast deletion tool for Amazon S3 with built-in safety features.
It serves as a purpose-built alternative to `aws s3 rm --recursive`, offering batch deletion, parallel workers, and safety features that the AWS CLI lacks.

Whether you're cleaning up terabytes of old logs, enforcing data retention policies, or purging versioned buckets, s3rm uses a streaming pipeline that keeps memory usage constant regardless of object count.

All features are available as a Rust library (`s3rm_rs` crate), so you can integrate S3 deletion into your own applications programmatically.

### Why s3rm?

Deleting millions of S3 objects is a surprisingly painful problem:

- **`aws s3 rm --recursive`** deletes objects one at a time in a single thread.
- **S3 Lifecycle Policies** are free but execution timing is not guaranteed, and they offer no filtering beyond prefix and tags.

s3rm solves these problems with batch deletion, parallel workers, comprehensive filtering, and safety features.

### How it works

```
ObjectLister → [Filters] → ObjectDeleter Workers → Terminator
     ↓              ↓              ↓                    ↓
  Parallel      Regex, size,   Batch API calls     Drains output
  pagination    time, Lua,     with retry logic    and closes
               metadata, tags                      the pipeline
```

Objects stream through the pipeline one stage at a time. The lister fetches keys from S3 using parallel pagination, filters narrow down which objects to delete, and a pool of concurrent workers executes batch deletions against the S3 API. Nothing is loaded into memory all at once — s3rm handles buckets of any size with constant memory usage.

## Features

### High performance

s3rm is implemented in Rust and uses the AWS SDK for Rust, which supports multithreaded asynchronous I/O.
The default configuration (`--worker-size 16`, `--batch-size 200`) achieves approximately 3,500 objects per second for standard S3 buckets, which approaches the practical throughput guideline of Amazon S3. Express One Zone directory buckets can achieve approximately 34,000 deletions per second with `--worker-size 256` and `--allow-parallel-listings-in-express-one-zone`.

- **Batch deletion** using S3's `DeleteObjects` API — up to 1,000 objects per request
- **Parallel workers** — up to 65,535 concurrent deletion workers
- **Parallel listing** — concurrent `ListObjectsV2` pagination for faster enumeration
- **Streaming pipeline** — constant memory usage regardless of the number of objects

### Powerful filtering

s3rm offers sophisticated object selection inherited from [s3sync](https://github.com/nidor1998/s3sync):
- Regular expression-based key filtering
- Content-Type filtering with regex
- Size constraints (smaller/larger than a threshold)
- Modification time constraints (before/after a timestamp)
- Custom filtering with a Lua script or user-defined Rust callback

The regular expression syntax is the same as [fancy_regex](https://docs.rs/fancy-regex/latest/fancy_regex/#syntax), which supports lookaround features.

All filters are combined with logical AND — an object must pass every active filter to be deleted.

### S3 versioning

S3 versioned buckets store multiple versions of each object. s3rm handles all scenarios:

- **Default behavior** — creates delete markers (objects appear deleted but previous versions are preserved)
- **`--delete-all-versions`** — permanently removes every version of matching objects, including delete markers
- **`--keep-latest-only`** — retains only the latest version of each object, deleting all older versions (requires `--delete-all-versions`)
- **`--filter-delete-marker-only`** — deletes only delete markers, leaving all object versions intact (requires `--delete-all-versions`)

### S3 Express One Zone support

s3rm supports [Amazon S3 Express One Zone](https://aws.amazon.com/s3/storage-classes/express-one-zone/), the high-performance, single-Availability Zone storage class designed for latency-sensitive workloads.

s3rm automatically detects Express One Zone directory buckets (by the `--x-s3` bucket name suffix) and adjusts its behavior:

- Parallel listing is disabled by default for Express One Zone, because parallel listing may return in-progress multipart upload objects in this storage class.
- You can re-enable parallel listing with `--allow-parallel-listings-in-express-one-zone` if your use case allows it.
- The `s3express:CreateSession` permission is included in the [required permissions](#s3-permissions).

### User-defined metadata filtering

You can filter objects based on user-defined metadata.
Example: `--filter-include-metadata-regex 'key1=(value1|xxx),key2=value2'`, `--filter-exclude-metadata-regex 'key1=(value1|xxx),key2=value2'`

Note: When using this option, additional API calls may be required to get the metadata of each object.

### Tagging filtering

You can filter objects based on tags.
This crate supports lookaround features.

For example, `'^(?!.*&test=true).*stage=first'` can be used to filter objects that do not contain `test=true` and that contain `stage=first` in the tags.
You can create regular expressions that combine multiple logical conditions with lookaround features — reducing the need for Lua scripts to filter objects with complex patterns.

Note: When using this option, additional API calls are required to get the tags of each object.

### Safety first

Unlike most S3 deletion tools, s3rm is designed with **safety as a first-class feature**:

- **Dry-run mode** (`-d`/`--dry-run`) — run the full pipeline (listing, filtering) but simulate deletions without making actual S3 API calls. Each object that would be deleted is logged with a `[dry-run]` prefix, and summary statistics are displayed.
- **Confirmation prompt** — before any destructive operation, s3rm displays the target path with colored text and requires the full word "yes" to proceed. Abbreviated responses like "y" are rejected.
- **Max-delete threshold** (`--max-delete N`) — set a hard limit on how many objects can be deleted in a single run. The pipeline cancels gracefully once the threshold is reached.
- **Force flag** (`-f`/`--force`) — skip confirmation prompts for scripted or CI/CD use.
- **Non-TTY detection** — automatically disables interactive prompts when running in non-interactive environments (CI/CD pipelines, cron jobs).

If you use s3rm for the first time, use the `--dry-run` option to preview the operation.

### Optimistic locking

With `--if-match`, s3rm uses each object's own ETag (obtained during listing) to include the `If-Match` header in deletion requests.
This prevents race conditions — if another process modifies an object after s3rm listed it, the deletion is skipped rather than removing an object that has changed.

This is the same optimistic locking mechanism available in [s3sync](https://github.com/nidor1998/s3sync).

### Robust retry logic

s3rm uses two layers of retry:

1. **AWS SDK retries** — the AWS SDK for Rust automatically retries transient API failures (5xx, throttling) with exponential backoff. Configured via `--aws-max-attempts` and `--initial-backoff-milliseconds`.
2. **Batch partial-failure fallback** — when a `DeleteObjects` batch request partially fails, s3rm classifies each failed key by error code. Keys that failed with a retryable error (`InternalError`, `SlowDown`, `ServiceUnavailable`, `RequestTimeout`) are retried individually using the `DeleteObject` API. This fallback is controlled by `--force-retry-count` (default: 0, disabled).

Non-retryable errors (e.g., `AccessDenied`) are logged and skipped immediately.

For more information, see [Retry logic detail](#retry-logic-detail).

### Low memory usage

Memory usage is low and does not depend on the number of objects.
The streaming pipeline processes objects as they flow through — nothing is loaded into memory all at once.
s3rm can handle buckets with billions of objects without increasing memory consumption.

### Rate limiting

With `--rate-limit-objects`, you can cap deletion throughput in objects per second.
This is useful to avoid S3 throttling (`SlowDown` responses) or to control API costs.

### Easy to use

s3rm is designed to be easy to use.
The default settings work for most scenarios without additional tuning.

For example, in an IAM role environment, the following command will preview all objects that would be deleted:

```bash
s3rm --dry-run s3://bucket-name/prefix
```

And the following command will delete them with confirmation:

```bash
s3rm s3://bucket-name/prefix
```

### Flexibility

s3rm is designed to adapt to a wide range of deletion scenarios:

- **12 CLI filter options plus programmable Lua/Rust filter callbacks** — regex on keys, content-type, user-defined metadata, and tags; size thresholds; modification time ranges; plus Lua scripting callbacks. See [Filtering order](#filtering-order) for the complete list.
- **S3-compatible services (best-effort)** — `--target-endpoint-url` and `--target-force-path-style` are available for use with MinIO, Wasabi, Cloudflare R2, and other S3-compatible storage. Such services are generally usable, but they are not part of the official test matrix, so behavior can differ between services. See [Custom endpoint](#custom-endpoint).
- **S3 Express One Zone** — automatically detects Express One Zone directory buckets and adjusts listing behavior accordingly. See [S3 Express One Zone support](#s3-express-one-zone-support).
- **CLI and library** — use s3rm as a standalone CLI tool or embed it as a Rust library in your own applications with custom filter and event callbacks.
- **Configurable everything** — worker count (1 to 65,535), batch size (1 to 1,000), retry attempts, rate limiting, timeouts, parallel listing depth, and more. All options can be set via CLI flags or environment variables.
- **Cross-platform** — pre-built binaries for Linux (glibc and musl), Windows, and macOS on both x86_64 and ARM64.

### Observability

- **Progress bar** — real-time display of objects deleted, bytes reclaimed, and deletion rate (using [indicatif](https://docs.rs/indicatif/latest/indicatif/))
- **Configurable verbosity** — from silent (`-qq`) to debug (`-vvv`)
- **JSON logging** (`--json-tracing`, requires `--force` or `--dry-run`) — structured logs for integration with log aggregation systems
- **Event callbacks** — receive real-time deletion events via Lua scripts or Rust callbacks
- **Colored output** — ANSI colors for improved readability (automatically disabled in non-TTY environments)

### Lua scripting support

You can use a [Lua](https://www.lua.org) (5.5) script to implement custom filtering and event handling.
`--filter-callback-lua-script` and `--event-callback-lua-script` options are available for this purpose.
Lua is widely recognized as a fast scripting language. The Lua engine is embedded in s3rm, so you can use Lua scripts without any additional dependencies.

By default, Lua scripts run in safe mode, so they cannot use Lua's OS or I/O library functions.
If you want to allow more Lua libraries, you can use `--allow-lua-os-library` or `--allow-lua-unsafe-vm` options.

Lua scripting support is included by default. To build without it, use `cargo build --release --no-default-features`.

Example Lua filter script (`my_filter.lua`):

```lua
-- Return true to delete the object, false to skip it.
-- The return value must be a boolean: any other value (e.g. 0 or "false")
-- is an error that stops the run. nil skips the object.
-- The 'obj' table has fields: key, size, last_modified, version_id,
-- e_tag, is_latest, is_delete_marker
function filter(obj)
    -- Delete only .tmp files larger than 1 KB
    return string.find(obj.key, "%.tmp$") ~= nil and obj.size > 1024
end
```

```bash
s3rm --filter-callback-lua-script my_filter.lua --force s3://my-bucket/data/
```

### User-defined filter callback

If you are familiar with Rust, you can use `UserDefinedFilterCallback` to implement custom filtering logic via the library API.
Thanks to Rust's clear compiler error messages and robust language features, even software engineers unfamiliar with the language can implement it easily.
To use `UserDefinedFilterCallback`, implement the `FilterCallback` trait.

```rust
use async_trait::async_trait;
use s3rm_rs::types::filter_callback::FilterCallback;
use s3rm_rs::types::S3Object;
use anyhow::Result;

struct MyFilter;

#[async_trait]
impl FilterCallback for MyFilter {
    async fn filter(&mut self, object: &S3Object) -> Result<bool> {
        // Return true to delete, false to skip
        Ok(object.key().ends_with(".tmp"))
    }
}
```

### User-defined event callback

If you are familiar with Rust, you can use `UserDefinedEventCallback` to implement custom event handling logic, such as logging, monitoring, or custom actions during deletion operations.
To use `UserDefinedEventCallback`, implement the `EventCallback` trait.

```rust
use async_trait::async_trait;
use s3rm_rs::types::event_callback::{EventCallback, EventData};

struct MyEventHandler;

#[async_trait]
impl EventCallback for MyEventHandler {
    async fn on_event(&mut self, event: EventData) {
        println!("Event: {:?}, Key: {:?}", event.event_type, event.key);
    }
}
```

### Library-first design

s3rm is designed as a library first. The CLI binary is a thin wrapper over the s3rm library.
All CLI features are available programmatically through the `s3rm_rs` crate.

This means you can:
- Integrate S3 bulk deletion into your own Rust applications
- Register custom filter and event callbacks programmatically
- Build custom deletion workflows with full async/await support

## Requirements

- x86_64 Linux (kernel 3.2 or later)
- ARM64 Linux (kernel 4.1 or later)
- Windows 11 (x86_64, aarch64)
- macOS 11.0 or later (aarch64, x86_64)

All features are tested on the above platforms.

s3rm is distributed as a single binary with no dependencies (except glibc), so it can be easily run on the above platforms.
Linux musl statically linked binary is also available.

AWS credentials are required. s3rm supports all standard AWS credential mechanisms:
- Environment variables (`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`)
- AWS credentials file (`~/.aws/credentials`)
- AWS config file (`~/.aws/config`) with profiles
- IAM instance roles (EC2, ECS, Lambda)
- SSO/federated authentication

For more information, see [SDK authentication with AWS](https://docs.aws.amazon.com/sdk-for-rust/latest/dg/credentials.html).

## Installation

### Pre-built binaries

Download the latest binary from [GitHub Releases](https://github.com/nidor1998/s3rm-rs/releases).

### Build from source

s3rm requires Rust 1.100.0 or later.

```bash
# Clone the repository
git clone https://github.com/nidor1998/s3rm-rs.git
cd s3rm-rs

# Build release binary
cargo build --release

# The binary is at ./target/release/s3rm
```

Lua scripting support is included by default. To build without it:

```bash
cargo build --release --no-default-features
```

### As a Rust library

s3rm can be used as a Rust library.
The s3rm CLI is a very thin wrapper over the s3rm library. All CLI features are available in the library.

Add to your `Cargo.toml`:

```toml
[dependencies]
s3rm-rs = "1"
```

See [Library API](#library-api) for usage examples.

## Usage

AWS credentials are required to use s3rm. IAM Roles, AWS CLI Profile, environment variables, etc. are supported.
By default, s3rm obtains credentials from many locations (IAM Roles, environment variables, etc.).

Region is required. It can be specified in the profile, environment, or command line options.

A prefix is optional. If not specified, the entire bucket will be targeted.

If you specify a prefix, **s3rm doesn't automatically add a trailing slash.**
For example, if you specify `s3://bucket-name/prefix`, s3rm will target objects whose keys start with `prefix` (including `prefix/foo` and `prefixbar`).
If you specify `s3://bucket-name/prefix/`, only objects under the `prefix/` directory are targeted.

If you use s3rm for the first time, you should use the `--dry-run` option to preview the operation.

For all options, see `s3rm --help`.

### Delete by prefix

The simplest usage — delete all objects under a given S3 prefix:

```bash
s3rm s3://my-bucket/logs/2023/
```

You'll be asked to confirm before any objects are deleted:

```
WARNING: All objects matching prefix s3://my-bucket/logs/2023/  will be deleted.
Use --dry-run to preview which objects would be deleted without actually removing them.

Type 'yes' to confirm deletion:
```

### Dry-run mode

Preview exactly what would happen without deleting anything:

```bash
s3rm --dry-run s3://my-bucket/logs/2023/
```

Each object that would be deleted is logged at info level with a `[dry-run]` prefix, and summary statistics are displayed at the end.

### Force mode (skip confirmation)

Skip the confirmation prompt for automated use:

```bash
s3rm --force s3://my-bucket/temp/
```

### Delete with regex filter

Delete only `.tmp` files:

```bash
s3rm --filter-include-regex '.*\.tmp$' --force s3://my-bucket/data/
```

Exclude certain files from deletion:

```bash
s3rm --filter-exclude-regex '.*\.keep$' --force s3://my-bucket/data/
```

### Delete by size

Delete objects smaller than 1 KB (likely empty or corrupt):

```bash
s3rm --filter-smaller-size 1KB --force s3://my-bucket/uploads/
```

Delete objects larger than 1 GB:

```bash
s3rm --filter-larger-size 1GiB --force s3://my-bucket/backups/
```

### Delete by modified time

Delete objects older than a specific date:

```bash
s3rm --filter-mtime-before 2023-01-01T00:00:00Z --force s3://my-bucket/logs/
```

Delete objects modified after a specific date:

```bash
s3rm --filter-mtime-after 2024-06-01T00:00:00Z --force s3://my-bucket/temp/
```

### Combined filters

Filters combine with logical AND. Delete `.log` files older than 90 days and smaller than 10 MB:

```bash
s3rm \
  --filter-include-regex '.*\.log$' \
  --filter-mtime-before 2024-09-01T00:00:00Z \
  --filter-smaller-size 10MiB \
  --force \
  s3://my-bucket/logs/
```

### Delete all versions

On versioned buckets, delete every version of every object under a prefix:

```bash
s3rm --delete-all-versions --force s3://my-bucket/old-data/
```

### Keep only latest versions

On versioned buckets, delete all older versions while keeping only the latest version of each object:

```bash
s3rm --keep-latest-only --delete-all-versions --force s3://my-bucket/data/
```

This is useful for enforcing version retention policies — it cleans up old versions while preserving the current state of every object. Can be combined with `--filter-include-regex` or `--filter-exclude-regex` to target specific keys.

### Delete only delete markers

On versioned buckets, delete only the delete markers while leaving all object versions intact:

```bash
s3rm --filter-delete-marker-only --delete-all-versions --force s3://my-bucket/data/
```

This is useful for "undeleting" objects — removing the delete markers makes the underlying object versions visible again. Can be combined with other filters like `--filter-include-regex` to target specific keys.

### Set a deletion limit

Stop after deleting 1,000 objects (safety net for large buckets):

```bash
s3rm --max-delete 1000 --force s3://my-bucket/data/
```

### Custom endpoint

You can specify a custom endpoint URL via `--target-endpoint-url`. This can be used for AWS-side endpoints as well as for S3-compatible storage.

> **Note on S3-compatible storage:** s3rm targets **Amazon S3** (including S3 Express One Zone) as its primary platform. S3-compatible (non-AWS) storage is supported on a **best-effort basis**: the `--target-endpoint-url` and `--target-force-path-style` flags are generally usable against such services, but they are not part of the official test matrix, so behavior can differ between services and change between releases. Features that depend on Amazon-S3-specific semantics may be unavailable or behave differently — notably conditional deletion (`--if-match`, see [Optimistic locking detail](#optimistic-locking-detail)), batch deletion via `DeleteObjects` (see [`--batch-size`](#--batch-size)), and object-version and delete-marker handling. Bug reports and questions about S3-compatible storage are welcome and will be looked at on a best-effort basis, but they are lower priority than Amazon S3 issues, fixes are not guaranteed, and problems that originate in the storage service itself belong with that service's operator.

Warning: You may need to specify `--target-force-path-style`.

```bash
s3rm \
  --target-endpoint-url https://minio.example.com:9000 \
  --target-force-path-style \
  --force \
  s3://my-bucket/data/
```

### Specify credentials

```bash
s3rm --target-access-key YOUR_KEY --target-secret-access-key YOUR_SECRET --force s3://bucket-name/prefix
```

### Specify region

```bash
s3rm --target-region us-west-2 --force s3://bucket-name/prefix
```

## Detailed information

### Pipeline architecture

s3rm uses a streaming pipeline architecture with four stages connected by async channels:

1. **ObjectLister** — Lists objects from S3 using `ListObjectsV2` (or `ListObjectVersions` when `--delete-all-versions` is enabled). Supports parallel pagination for fast enumeration.
2. **Filter stages** — A chain of filters that narrow down which objects to delete. Objects flow through each filter in sequence — if any filter rejects an object, it is skipped.
3. **ObjectDeleter** — A pool of concurrent workers that execute batch deletions using the `DeleteObjects` API (or `DeleteObject` for single-object mode). Includes retry logic for partial failures.
4. **Terminator** — Drains the final output channel, allowing upstream stages to complete without blocking.

Each stage runs as an independent async task. Objects stream through the pipeline without being buffered in memory.

### Batch deletion detail

By default, s3rm groups objects into batches of `--batch-size` (default: 200) and uses the S3 `DeleteObjects` API to delete up to 1,000 objects per request. This dramatically reduces the number of API calls compared to deleting objects one at a time.

If `--batch-size` is set to 1, s3rm uses the `DeleteObject` API for single-object deletion. This may be needed for S3-compatible services that don't support batch deletion.

When a batch deletion partially fails (some objects deleted, some errors), s3rm records the successfully deleted objects and classifies each failure by error code. Retryable failures are retried individually using `DeleteObject` API calls (see [Retry logic detail](#retry-logic-detail)).

### Retry logic detail

s3rm has two retry layers:

**Layer 1: AWS SDK retries (all API calls)**

Every S3 API call (including `DeleteObjects`, `DeleteObject`, `ListObjectsV2`, etc.) is automatically retried by the AWS SDK for Rust using its standard retry strategy with exponential backoff. Configure this with:
- `--aws-max-attempts` (default: 10) — maximum attempts per API call
- `--initial-backoff-milliseconds` (default: 100ms) — initial backoff duration, doubled on each retry

**Layer 2: Batch partial-failure fallback (batch mode only)**

When a `DeleteObjects` batch request succeeds at the API level but reports per-key errors in its response, s3rm handles each failed key individually:
- **Retryable errors** (`InternalError`, `SlowDown`, `ServiceUnavailable`, `RequestTimeout`) — s3rm falls back to individual `DeleteObject` API calls for these keys, retrying up to `--force-retry-count` times (default: 0, meaning no fallback retries). The interval between fallback attempts is a fixed delay of `--force-retry-interval-milliseconds` (default: 1000ms). Each individual `DeleteObject` call also benefits from the AWS SDK's own retry logic (Layer 1).
- **Non-retryable errors** (e.g., `AccessDenied`, `NoSuchKey`) — logged and added to failures immediately without retry.

This fallback only applies in batch mode (`--batch-size` > 1). In single-object mode (`--batch-size 1`), the `SingleDeleter` does not perform application-level retries — it relies solely on the AWS SDK's built-in retry logic.

If an object fails after all retries are exhausted, s3rm logs the failure and continues processing remaining objects. The final exit code reflects whether any failures occurred.

### Filtering order

s3rm filters objects in the following order:

1. `--filter-delete-marker-only`
2. `--filter-mtime-before`
3. `--filter-mtime-after`
4. `--filter-smaller-size`
5. `--filter-larger-size`
6. `--filter-include-regex`
7. `--filter-exclude-regex`
8. `--keep-latest-only`
9. `FilterCallback (--filter-callback-lua-script / UserDefinedFilterCallback)`
10. `--filter-include-content-type-regex`
11. `--filter-exclude-content-type-regex`
12. `--filter-include-metadata-regex`
13. `--filter-exclude-metadata-regex`
14. `--filter-include-tag-regex`
15. `--filter-exclude-tag-regex`

Filters that require additional API calls (content type, metadata, tags) are applied last to minimize unnecessary requests.

#### Delete markers and attribute filters

Delete markers have no size, content-type, user metadata, or tags. When you run with `--delete-all-versions`, the
size filters (`--filter-smaller-size`, `--filter-larger-size`) and the content-type, metadata, and tag filters
therefore **exclude delete markers from deletion** — a delete marker cannot match a property it does not have, and
deleting a *latest* delete marker would resurrect the object it hides, which an attribute-scoped run never intends.

As a result:

- A full purge (`--delete-all-versions` with no size/attribute filter) still deletes delete markers.
- `--filter-delete-marker-only` still deletes delete markers, and can be combined with modification-time filters
  (markers have a last-modified time). It cannot be combined with the size/content-type/metadata/tag filters, because
  that would select nothing.
- Modification-time filters (`--filter-mtime-before`, `--filter-mtime-after`) and key regex filters
  (`--filter-include-regex`, `--filter-exclude-regex`) apply to delete markers normally.

### Confirmation prompt detail

By default, s3rm displays a warning with the target S3 path in colored text and requires explicit confirmation before proceeding:

```
WARNING: All objects matching prefix s3://my-bucket/important-data/  will be deleted.
Use --dry-run to preview which objects would be deleted without actually removing them.

Type 'yes' to confirm deletion:
```

Only the exact string "yes" is accepted. Any other input — including "y", "Y", "Yes", or "YES" — is rejected, and the operation is cancelled. This is intentional to prevent accidental deletions.

The confirmation prompt is skipped when:
- `--force` flag is provided
- `--dry-run` mode is enabled (no actual deletions occur)
- Running in a non-TTY environment (stdin is not a terminal)

### Dry-run mode detail

With `--dry-run`, s3rm runs the full pipeline (listing, filtering) but simulates deletions without making actual S3 API calls:

- Each object that would be deleted is logged at info level with a `[dry-run]` prefix
- Summary statistics (object count, total size) are displayed at the end
- The minimum verbosity level is info, regardless of `-q` flags, so that deletion previews are always visible
- No confirmation prompt is shown (since nothing will be deleted)

This is the recommended first step when targeting any new prefix or filter combination.

### Versioning support detail

Without `--delete-all-versions`, deleting from a versioned bucket creates delete markers. The objects appear deleted but previous versions are preserved and can be recovered.

With `--delete-all-versions`, s3rm uses `ListObjectVersions` instead of `ListObjectsV2` to enumerate every version of every object (including delete markers), and permanently deletes them all. Each version counts as a separate object in progress statistics.

With `--keep-latest-only --delete-all-versions`, s3rm lists all versions but only deletes the non-latest ones, keeping the latest version of each object intact. This is useful for enforcing version retention policies. The target bucket must have versioning enabled; otherwise s3rm returns an error.

### Optimistic locking detail

With `--if-match`, s3rm uses each object's ETag (obtained during listing) to include the `If-Match` header in deletion requests.

This serves as optimistic locking — it prevents s3rm from deleting an object that has been modified by another process after s3rm listed it. If the ETag has changed, the deletion is skipped and a warning is logged.

Note: `--if-match` uses single-object `DeleteObject` API calls (not batch deletion), which may reduce throughput. Use this option when correctness in concurrent environments matters more than raw speed.

Note: `--if-match` cannot be used with `--delete-all-versions`. S3 does not support If-Match conditional headers when deleting by version ID (returns `NotImplemented`).

It is a challenging topic to understand, please refer to [AWS documentation](https://docs.aws.amazon.com/AmazonS3/latest/userguide/conditional-requests.html).

Note: Few S3-compatible storage services support conditional requests.

### Memory usage detail

s3rm's streaming pipeline means memory usage is constant regardless of how many objects are in the bucket. Objects are streamed through the pipeline as they are listed — they are never all held in memory at once.

Memory usage primarily depends on:
- The number of workers (`--worker-size`)
- The internal listing queue size (`--object-listing-queue-size`)

The default settings are suitable for buckets of any size.

### Parallel object listing

By default, s3rm lists objects in parallel (default 16 workers).
The parallel listing is enabled up to the second level of subdirectories or prefixes.
The depth is configurable with `--max-parallel-listing-max-depth` option.

For example, if the target is `s3://bucket-name/prefix/` and there are many objects under `prefix/dir1`, `prefix/dir2`, ..., s3rm lists objects under these prefixes in parallel.

You can configure the number of parallel listing workers with `--max-parallel-listings` option.
If set to 1, parallel listing is disabled.

With Express One Zone storage class, parallel listing may return in-progress multipart upload objects.
So, parallel listing is disabled by default for Express One Zone. You can enable it with `--allow-parallel-listings-in-express-one-zone`.

When `--delete-all-versions` is specified, parallel listing is disabled.

### S3 Permissions

s3rm requires the following S3 permissions:

```
"Action": [
    "s3:DeleteObject",
    "s3:DeleteObjectVersion",
    "s3:GetBucketVersioning",
    "s3:ListBucket",
    "s3:ListBucketVersions",
    "s3express:CreateSession"
]
```

Additional permissions may be needed depending on features used:
- `s3:HeadObject` / `s3:GetObjectTagging` — when using metadata or tag filters

### Lua VM

Each type of callback has its own Lua VM and memory limit.
The Lua VM is shared between workers and called serially.
Each Lua script is loaded and compiled once at startup and lives until the end of the deletion operation.

### Lua VM security

By default, a Lua script runs in safe mode.
Lua's [Operating System facilities](https://www.lua.org/manual/5.5/manual.html#6.10)
and [Input and Output Facilities](https://www.lua.org/manual/5.5/manual.html#6.9) are disabled by default.
This is because these facilities can be used to execute arbitrary commands, which can be a security risk (especially set-uid/set-gid programs).
Also, Lua VM is not allowed to load unsafe standard libraries or C modules.

If these restrictions are too strict, you can use `--allow-lua-os-library` or `--allow-lua-unsafe-vm` options.

Note: The statically linked binary cannot load C modules.

### Lua script error

If a filter callback Lua script raises an error, s3rm will stop the operation and exit with error code `1`.
The same applies when `filter()` returns anything other than a boolean or `nil`: Lua truthiness is not applied, so
write `return string.find(obj.key, "%.tmp$") ~= nil` instead of `return string.find(obj.key, "%.tmp$")`.
Objects selected before the error may already have been deleted (none are with `--dry-run`), so check what was deleted before retrying, and check a new script with `--dry-run` first.
An event callback Lua script does not stop the operation — just shows a warning message.

### Size suffixes

Options that take a size (`--filter-smaller-size`, `--filter-larger-size`, and `--lua-vm-memory-limit`) accept a plain
number of bytes or a number with a suffix such as `KB`, `KiB`, `MB`, `MiB`, `GB`, `GiB`.

The last letter of the suffix is case-sensitive: an uppercase `B` means bytes, and a lowercase `b` means bits.  
A value written with a lowercase `b` is parsed as bits, so it is one eighth of the value written with an uppercase `B`.  
A bit count that is not a multiple of 8 is rounded up to the next whole byte (e.g. `1b` is 1 byte, and `9b` is 2 bytes).

| Value  | Meaning     | Bytes         |
|--------|-------------|---------------|
| `8MiB` | 8 mebibytes | 8,388,608     |
| `8MB`  | 8 megabytes | 8,000,000     |
| `8Mib` | 8 mebibits  | 1,048,576     |
| `8mb`  | 8 megabits  | 1,000,000     |
| `5GiB` | 5 gibibytes | 5,368,709,120 |
| `5gib` | 5 gibibits  | 671,088,640   |

For example, `--filter-larger-size 100mb` matches objects of 12.5MB or larger, not 100MB or larger.  
Always write the suffix with an uppercase `B` (`MB`, `MiB`, `GB`, `GiB`) unless you intend bits.

### CLI process exit codes

- 0: Exit without error
- 1: Exit with error
- 2: Invalid arguments
- 3: Exit with warning (partial failure; use `--warn-as-error` to treat as error)
- 101: Abnormal termination (internal panic)
- 130: Interrupted by Ctrl+C (SIGINT; 128 + signal number, the conventional shell encoding)

## Advanced options

### --worker-size

The number of concurrent deletion workers. More workers can increase throughput, but may increase S3 throttling.
Default: 16

### --batch-size

Objects grouped per `DeleteObjects` API call. Default: 200. Range: 1–1,000.
Set to 1 to use single-object `DeleteObject` API calls.

### --max-parallel-listings

The number of concurrent listing operations. Default: 16.
More parallel listings speed up enumeration of large prefixes.

### --max-parallel-listing-max-depth

Maximum depth (subdirectory/prefix) of parallel listings. Default: 2.
In some cases, parallel listing at deeper levels may improve performance.

### --rate-limit-objects

Maximum objects per second. Minimum: 10.
Useful to avoid S3 throttling or control API costs.

### --filter-include-regex/--filter-exclude-regex

Regular expression filters for object keys.
The regular expression syntax is the same as [fancy_regex](https://docs.rs/fancy-regex/latest/fancy_regex/#syntax), which supports lookaround features.

### --if-match

Add an `If-Match` header for DeleteObject requests.
This is for optimistic locking — prevents deleting objects that were modified since listing.

### --max-delete

Don't delete more than a specified number of objects.
The pipeline cancels gracefully once the limit is reached.

### -v

s3rm uses [tracing-subscriber](https://docs.rs/tracing-subscriber/latest/tracing_subscriber/) for tracing.
More occurrences increase the verbosity.
For example, `-v`: show `info`, `-vv`: show `debug`, `-vvv`: show `trace`
By default, s3rm shows warning and error messages.

`info` and `debug` messages are useful for troubleshooting. `trace` messages are useful for debugging.

You can also use `-q`, `-qq` to reduce the verbosity.

### --aws-sdk-tracing

For troubleshooting, s3rm can output the AWS SDK for Rust's tracing information.

### --auto-complete-shell

Generate shell completion scripts:

```bash
s3rm --auto-complete-shell bash
s3rm --auto-complete-shell zsh
s3rm --auto-complete-shell fish
s3rm --auto-complete-shell powershell
s3rm --auto-complete-shell elvish
```

### --help

For more information, see `s3rm --help`.

## All command line options

<details>
<summary>Click to expand to view all command line options</summary>

### General

| Option | Short | Default | Description |
|--------|-------|---------|-------------|
| `--dry-run` | `-d` | `false` | Preview deletions without executing them |
| `--force` | `-f` | `false` | Skip confirmation prompt |
| `--show-no-progress` | | `false` | Hide the progress bar |
| `--delete-all-versions` | | `false` | Delete all versions including delete markers |
| `--keep-latest-only` | | `false` | Keep only the latest version, delete older versions (requires `--delete-all-versions`) |
| `--max-delete` | | | Stop after deleting this many objects |

### Filtering

| Option | Description |
|--------|-------------|
| `--filter-delete-marker-only` | Delete only delete markers (requires `--delete-all-versions`) |
| `--filter-include-regex` | Delete only objects whose key matches this regex |
| `--filter-exclude-regex` | Skip objects whose key matches this regex |
| `--filter-include-content-type-regex` | Delete only objects whose content type matches |
| `--filter-exclude-content-type-regex` | Skip objects whose content type matches |
| `--filter-include-metadata-regex` | Delete only objects whose metadata matches (extra API call) |
| `--filter-exclude-metadata-regex` | Skip objects whose metadata matches (extra API call) |
| `--filter-include-tag-regex` | Delete only objects whose tags match (extra API call) |
| `--filter-exclude-tag-regex` | Skip objects whose tags match (extra API call) |
| `--filter-mtime-before` | Delete only objects modified before this time (RFC 3339) |
| `--filter-mtime-after` | Delete only objects modified at or after this time (RFC 3339) |
| `--filter-smaller-size` | Delete only objects smaller than this size (see [Size suffixes](#size-suffixes)) |
| `--filter-larger-size` | Delete only objects larger than or equal to this size (see [Size suffixes](#size-suffixes)) |

### Tracing/Logging

| Option | Default | Description |
|--------|---------|-------------|
| `-v` / `-vv` / `-vvv` | Warn | Increase verbosity level |
| `-q` / `-qq` | | Decrease verbosity (quiet / silent) |
| `--json-tracing` | `false` | Output structured JSON logs (requires `--force` or `--dry-run`) |
| `--aws-sdk-tracing` | `false` | Include AWS SDK internal traces |
| `--span-events-tracing` | `false` | Include span open/close events |
| `--disable-color-tracing` | `false` | Disable colored log output |

### AWS Configuration

| Option | Description |
|--------|-------------|
| `--aws-config-file` | Path to AWS config file |
| `--aws-shared-credentials-file` | Path to AWS shared credentials file |
| `--target-profile` | AWS CLI profile name |
| `--target-access-key` | AWS access key ID |
| `--target-secret-access-key` | AWS secret access key |
| `--target-session-token` | AWS session token |
| `--target-region` | AWS region |
| `--target-endpoint-url` | Custom S3-compatible endpoint URL |
| `--target-force-path-style` | Use path-style access (default: `false`) |
| `--target-accelerate` | Enable S3 Transfer Acceleration (default: `false`) |
| `--target-request-payer` | Enable requester-pays (default: `false`) |
| `--disable-stalled-stream-protection` | Disable stalled stream protection (default: `false`) |

### Performance

| Option | Default | Description |
|--------|---------|-------------|
| `--worker-size` | `16` | Concurrent deletion workers (1–65535) |
| `--batch-size` | `200` | Objects per batch deletion request (1–1000) |
| `--max-parallel-listings` | `16` | Concurrent listing operations |
| `--max-parallel-listing-max-depth` | `2` | Maximum depth for parallel listings |
| `--rate-limit-objects` | | Maximum objects/second (minimum: 10) |
| `--object-listing-queue-size` | `200000` | Internal queue size for object listing |
| `--allow-parallel-listings-in-express-one-zone` | `false` | Allow parallel listings in Express One Zone storage |

### Retry Options

| Option | Default | Description |
|--------|---------|-------------|
| `--aws-max-attempts` | `10` | Maximum retry attempts per AWS SDK API call |
| `--initial-backoff-milliseconds` | `100` | Initial exponential backoff for SDK retries (ms) |
| `--force-retry-count` | `0` | Fallback retries per key on batch partial failures (batch mode only) |
| `--force-retry-interval-milliseconds` | `1000` | Fixed interval between batch fallback retries (ms) |

### Timeout Options

| Option | Description |
|--------|-------------|
| `--operation-timeout-milliseconds` | Overall operation timeout |
| `--operation-attempt-timeout-milliseconds` | Per-attempt operation timeout |
| `--connect-timeout-milliseconds` | Connection timeout |
| `--read-timeout-milliseconds` | Read timeout |

### Advanced

| Option | Default | Description |
|--------|---------|-------------|
| `--if-match` | `false` | ETag-based conditional deletion (optimistic locking) |
| `--warn-as-error` | `false` | Treat warnings as errors (exit code 1 instead of 3) |
| `--max-keys` | `1000` | Max objects per list request (1–32767) |
| `--auto-complete-shell` | | Generate shell completions (bash, zsh, fish, powershell, elvish) |

### Lua scripting support (enabled by default)

| Option | Default | Description |
|--------|---------|-------------|
| `--filter-callback-lua-script` | | Path to Lua filter callback script |
| `--event-callback-lua-script` | | Path to Lua event callback script |
| `--allow-lua-os-library` | `false` | Allow Lua OS/IO library access |
| `--lua-vm-memory-limit` | `64MiB` | Memory limit for the Lua VM (see [Size suffixes](#size-suffixes)) |

### Dangerous

| Option | Default | Description |
|--------|---------|-------------|
| `--allow-lua-unsafe-vm` | `false` | Remove all Lua sandbox restrictions |

All options can also be set via environment variables. The environment variable name matches the long option name in `SCREAMING_SNAKE_CASE` with hyphens converted to underscores (e.g., `--worker-size` becomes `WORKER_SIZE`, `--aws-max-attempts` becomes `AWS_MAX_ATTEMPTS`, `--filter-include-regex` becomes `FILTER_INCLUDE_REGEX`).

**Precedence:** CLI arguments > environment variables > defaults.

</details>

## CI/CD Integration

s3rm is designed to work seamlessly in automated pipelines.

### Non-interactive mode

In non-TTY environments (CI/CD pipelines, cron jobs), s3rm automatically disables interactive prompts. Always use `--force` for unattended execution:

```bash
s3rm --force s3://my-bucket/temp/
```

### JSON logging

Enable structured JSON logs for log aggregation systems (Datadog, Splunk, CloudWatch, etc.):

```bash
s3rm --json-tracing --force s3://my-bucket/temp/
```

`--json-tracing` cannot show the confirmation prompt, so it requires `--force` or `--dry-run`:

```bash
s3rm --json-tracing --dry-run s3://my-bucket/temp/
```

### Quiet mode

Suppress progress output for cleaner CI logs:

```bash
s3rm --show-no-progress --force s3://my-bucket/temp/
```

### Example CI script

Note: The `date -d` syntax below is GNU coreutils (Linux). On macOS, use `date -u -v-30d` instead.

```bash
#!/bin/bash
set -e

# Delete temp objects older than 30 days
s3rm \
  --filter-mtime-before "$(date -u -d '30 days ago' +%Y-%m-%dT%H:%M:%SZ)" \
  --force \
  --json-tracing \
  s3://my-bucket/temp/

exit_code=$?
if [ $exit_code -eq 3 ]; then
  echo "Warning: some deletions failed"
fi
```

### Example GitHub Actions

```yaml
- name: Cleanup old staging data
  run: |
    s3rm \
      --filter-mtime-before "$(date -u -d '7 days ago' +%Y-%m-%dT%H:%M:%SZ)" \
      --max-delete 10000 \
      --force \
      --json-tracing \
      s3://staging-bucket/deployments/
  env:
    AWS_ACCESS_KEY_ID: ${{ secrets.AWS_ACCESS_KEY_ID }}
    AWS_SECRET_ACCESS_KEY: ${{ secrets.AWS_SECRET_ACCESS_KEY }}
    AWS_DEFAULT_REGION: us-east-1
```

## Library API

s3rm is designed library-first. All CLI functionality is available programmatically through the `s3rm_rs` crate.

### Basic usage

```rust
use s3rm_rs::{build_config_from_args, DeletionPipeline, create_pipeline_cancellation_token};

#[tokio::main]
async fn main() {
    // Same arguments you would pass to the s3rm CLI.
    let config = build_config_from_args([
        "s3rm",
        "s3://my-bucket/logs/2024/",
        "--dry-run",
    ]).expect("invalid arguments");

    let token = create_pipeline_cancellation_token();
    let mut pipeline = DeletionPipeline::new(config, token).await;
    // The pipeline sends real-time stats to a channel for progress reporting.
    // Close the sender if you aren't reading from get_stats_receiver(),
    // otherwise the channel fills up and the pipeline stalls.
    pipeline.close_stats_sender();

    pipeline.run().await;

    // --- Error checking ---
    if pipeline.has_error() {
        if let Some(messages) = pipeline.get_error_messages() {
            for msg in &messages {
                eprintln!("Error: {msg}");
            }
        }
        std::process::exit(1);
    }

    let stats = pipeline.get_deletion_stats();
    println!("Deleted {} objects ({} bytes)",
        stats.stats_deleted_objects, stats.stats_deleted_bytes);
}
```

### Event types

| Event Type | Description |
|---|---|
| `PIPELINE_START` | Pipeline execution has started |
| `PIPELINE_END` | Pipeline execution has completed |
| `DELETE_COMPLETE` | An object was successfully deleted |
| `DELETE_FAILED` | An object deletion failed |
| `DELETE_FILTERED` | An object was filtered out (not deleted) |
| `PIPELINE_ERROR` | A pipeline-level error occurred |
| `DELETE_CANCEL` | The pipeline was cancelled |
| `STATS_REPORT` | Periodic statistics update |

## About testing

**Primary target: Amazon S3.**

S3-compatible storage is supported on a **best-effort basis**. The `--target-endpoint-url` flag is generally usable against non-AWS backends, but they are not tested and not validated against new releases, so behavior can differ between services. Bug reports specific to S3-compatible services are welcome and will be looked at on a best-effort basis, but they are lower priority than Amazon S3 issues and fixes are not guaranteed.

s3rm has been tested with Amazon S3. s3rm has comprehensive unit tests, property-based tests (proptest) covering 49 correctness properties, and 125 end-to-end integration tests across 17 test files.

### Running unit and property tests

```bash
cargo test
```

### Running E2E tests

E2E tests require live AWS credentials and are gated behind `#[cfg(e2e_test)]`.

```bash
# Run all E2E tests
RUSTFLAGS="--cfg e2e_test" cargo test --test 'e2e_*'

# Run a specific test file
RUSTFLAGS="--cfg e2e_test" cargo test --test e2e_deletion

# Run a specific test function
RUSTFLAGS="--cfg e2e_test" cargo test --test e2e_deletion -- e2e_basic_prefix_deletion
```

Available test files: `e2e_deletion`, `e2e_filter`, `e2e_versioning`, `e2e_safety`, `e2e_callback`, `e2e_optimistic`, `e2e_performance`, `e2e_tracing`, `e2e_retry`, `e2e_error`, `e2e_aws_config`, `e2e_combined`, `e2e_stats`, `e2e_express_one_zone`, `e2e_keep_latest_only`.

Express One Zone tests require the `S3RM_E2E_AZ_ID` environment variable (defaults to `apne1-az4` if unset).

S3-compatible storage is not tested when a new version is released.
Since there is no official certification for S3-compatible storage, comprehensive testing is not possible, so breakage on non-AWS backends may not be caught before a release. Reports about such breakage are handled on a best-effort basis.

## Fully AI-generated (human-verified) software

Every line of source code, every test, all documentation, CI/CD configuration, and this README were generated by AI using [Claude Code](https://docs.anthropic.com/en/docs/claude-code/overview) (Anthropic).

Human engineers authored the requirements, design specifications, and s3sync reference architecture. They thoroughly reviewed and verified the design, all source code, and all tests. All features of the initial build binary have been manually tested and verified by humans. All E2E test scenarios have been thoroughly verified by humans against live AWS S3. The development followed a spec-driven process: requirements and design documents were written first, and the AI generated code to match those specifications under continuous human oversight.

### Quality verification (by AI self-assessment, v1.8.0)

| Metric | Value |
|---|---|
| Production code | 9,133 lines of Rust (non-test code in `src/`, 71 source files) |
| Test code | 43,123 lines (4.72x production code) |
| Unit & property tests | 1,141 passing (1,082 lib + 43 binary + 16 CLI integration), 0 failing |
| Property-based tests (proptest) | 58 proptest macros across 21 test files |
| E2E integration tests | 144 tests across 18 test files, all verified against live AWS S3 |
| Total tests | 1,300 passing (1,141 unit/property + 144 E2E + 15 doc-tests), 0 failing |
| Code coverage (llvm-cov) | 98.92% lines, 98.43% functions |
| Static analysis (clippy) | 0 warnings |
| Dependency audit (cargo-deny) | advisories ok, bans ok, licenses ok, sources ok |
| Security review (Claude Code) | No issues found |
| Development | 701 commits, 94 PRs |
| Code reuse from [s3sync](https://github.com/nidor1998/s3sync) | ~90% of architecture |

The codebase was built through spec-driven development: 45 tasks executed sequentially, each as a separate PR with human oversight. Every pull request is reviewed by two AI tools ([GitHub Copilot](https://github.com/features/copilot) and [CodeRabbit](https://www.coderabbit.ai/)) and by a human reviewer before merging. Audit checkpoints verified implementation against specifications at multiple stages. Property-based testing (proptest) exercises correctness properties across randomized inputs, complementing deterministic unit tests and live-AWS end-to-end tests.

**Reliability assessment:** The systematic development process, high test density (about 4.7x test code to production code), zero static analysis warnings, clean dependency audit, 98%+ code coverage, and heavy reuse from a proven sibling project are strong quality indicators. As with any new software, reliability will be further demonstrated through real-world usage over time.

### AI assessment of safety and correctness (by Claude, Anthropic)

<details>
<summary>Click to expand the full AI assessment</summary>

> Assessment date: December 17, 2026
>
> Assessed version: s3rm-rs v1.8.0 (commit `7d6c174`; the files under `src/`, `tests/` and `examples/` are unchanged since the v1.8.0 release commit)
>
> Assessor: Claude Fable 5.2 (model ID `claude-fable-5-2`), Anthropic.
>
> Scope: every Rust file under `src/`, `tests/` and `examples/`, plus `build.rs`, `Cargo.toml`, `deny.toml` and the CI test workflow (about 50,000 lines of Rust). Nothing was sampled. This assessment was written from scratch for this revision.
>
> How the work was done: the assessor read all non-test code directly. The test code was read in full by five additional instances of the same model, each of which reported what the tests assert with file and line references. Two further instances reviewed the non-test code independently, without being given the assessor's conclusions; their findings were checked against the code before being included here. All of this is AI review, and the conclusions are the AI's own.
>
> What was run: `cargo fmt --check`, `cargo clippy --all-features --all-targets`, `cargo test --all-features` and `cargo deny check` were run locally on this revision. The E2E suite was compiled and linted under `--cfg e2e_test` but **not executed** by the assessor, because it deletes objects in a real AWS account; the maintainer runs it. The coverage figures come from the `lcov.info` file supplied by the maintainer (generated on December 8, 2026 from the unit and E2E runs combined); the assessor parsed that file and did not regenerate it.

**The question:** can s3rm be relied on to delete what the operator selected, and nothing else?

A deletion tool can fail in two ways. The operator can ask for the wrong thing (wrong bucket, wrong prefix, no preview), or the software can do something other than what was asked. The two are assessed separately below, followed by what the tests do and do not establish, the defects and limitations found, and a conclusion.

#### What the code does to limit operator mistakes

1. **Confirmation prompt** (`src/safety/mod.rs`). Without `--force` or `--dry-run`, the run stops and asks. The input line is trimmed of surrounding whitespace and must then equal `yes`; `y`, `YES`, an empty line and end-of-input are all treated as "no". A declined prompt prints `Deletion cancelled.` and exits with code 0. The prompt shows the target as `s3://bucket/prefix` and uses a stronger warning when no prefix was given. It does not show the active filters or whether `--delete-all-versions` is set.
2. **Dry-run.** With `--dry-run`, the delete worker builds a simulated result and does not call the deletion code at all. The three places in the code that send a delete request to S3 (`src/deleter/single.rs`, and two in `src/deleter/batch.rs`) are reachable only from one call in `src/deleter/mod.rs`, and that call is in the branch that is skipped when dry-run is on. Listing, `GetBucketVersioning`, `HeadObject` and `GetObjectTagging` (all read-only) still run, so the preview uses the same selection logic as a real run. `--dry-run` and `--force` cannot be combined.
3. **Non-interactive refusal.** When stdin or stdout is not a terminal, or JSON logging is on, a run without `--force` or `--dry-run` exits with code 2 before listing anything.
4. **`--max-delete`.** Each object that has passed every filter increments a shared counter before it is queued for deletion, and only objects whose count is within the limit are queued. The number of objects sent for deletion therefore cannot exceed the limit, with any number of workers. The details of what happens at the limit are listed under findings.
5. **Runtime checks that also apply to library callers** (`DeletionPipeline::check_prerequisites`). `--keep-latest-only` and `--filter-delete-marker-only` are refused without `--delete-all-versions` and on a bucket that was never versioned; `--if-match` is refused together with `--delete-all-versions`. A versioning-suspended bucket is treated as versioned.
6. **Express One Zone.** A bucket name ending in `--x-s3` switches the CLI to single-object deletion and sequential listing and skips the versioning check.
7. **Ctrl+C.** The signal handler is installed after the prompt, so Ctrl+C at the prompt ends the process immediately. During a run, Ctrl+C cancels all stages, unsent objects are dropped, and the process exits with code 130.

#### What the code does to limit the effect of software defects

- **Keys are never rewritten.** The prefix is passed to S3 as the `prefix` parameter of the listing call. Every key that S3 returns is used unchanged for `HeadObject`, `GetObjectTagging`, `DeleteObject` and `DeleteObjects`. No code joins, strips or re-encodes prefixes or keys.
- **Filters skip when in doubt.** Each filter returns "do not delete" when its configuration is missing, when a regex evaluation fails, when a timestamp cannot be converted, or when a size is negative. `--keep-latest-only` keeps every entry that S3 did not explicitly mark as non-latest. A Lua filter must return a boolean; `nil` keeps the object and any other type stops the run.
- **Delete markers are left alone when a filter cannot describe them.** Size, content-type, metadata and tag filters never select a delete marker, because removing a latest delete marker makes the hidden object visible again.
- **A failed lookup never leads to a deletion.** If `HeadObject` or `GetObjectTagging` returns 404 the object is skipped; any other error stops the whole run.
- **Batch responses are matched to the request.** The result of `DeleteObjects` is reconciled against the objects that were submitted (`reconcile` in `src/deleter/batch.rs`). An entry for a key that was not submitted is ignored. An object whose outcome the response does not determine is recorded as failed (`NotReported`) and is not retried. A retry always uses the submitted object's own key, version ID and ETag. Batches never exceed 1,000 objects.
- **Listing stops instead of looping or guessing.** A truncated page without a continuation token is an error, as is a page that repeats the previous token. An error or panic in any parallel listing task stops the run.
- **Failures are not reported as success.** Every stage runs in a supervised task, and `run()` waits for all of them before returning. A listing error, filter error or failed `DeleteObjects` request ends with exit code 1; per-object failures end with exit code 3 (1 with `--warn-as-error`); a panic ends with exit code 101. No path was found in which a failed deletion or a failed listing leads to exit code 0.
- **Credentials.** Secret keys and session tokens are zeroized on drop and redacted in debug output; `--help` hides values taken from the environment.

#### Result of the code review

Reading all non-test code, the assessor and the two independent review passes looked specifically for four things, and for Amazon S3 found no code path that does any of them:

- deleting an object outside the bucket and prefix the operator named;
- sending a delete request during `--dry-run`, after a declined prompt, or beyond `--max-delete`;
- starting a new delete request after a cancellation has been observed;
- exiting with code 0 after a deletion or listing failure.

This is a statement about what the review found, not a proof. The defects and limitations that were found are listed under "Findings and known limitations".

#### What was measured

| Check | Result on v1.8.0 |
|---|---|
| Library unit and property tests | 1,082 passed, 0 failed (run by the assessor) |
| Binary unit tests | 43 passed, 0 failed (run by the assessor) |
| CLI subprocess tests (exit codes, closed pipes, SIGINT) | 16 passed, 0 failed (run by the assessor) |
| Doc-tests | 15 passed, 0 failed (run by the assessor) |
| E2E tests against live Amazon S3 | 144 tests in 18 files; compiled and linted by the assessor, executed by the maintainer, not re-run here |
| `cargo fmt --check` | clean |
| `cargo clippy --all-features --all-targets` (also under `--cfg e2e_test`) | 0 warnings |
| `cargo deny check` | advisories ok, bans ok, licenses ok, sources ok; 2 warnings for yanked crate versions (`serde` 1.0.229, `serde_core` 1.0.229) |
| Line coverage, all instrumented lines (`lcov.info`) | 16,480 of 16,660 = 98.92% |
| Function coverage (`lcov.info`) | 1,820 of 1,849 = 98.43% |
| Line coverage, non-test code only (computed from `lcov.info`) | 5,223 of 5,275 = 99.01% |
| Branch coverage | not recorded in `lcov.info` |

About the coverage figures:

- The 98.92% figure counts test code as well as non-test code, because the unit tests live in the same files. The non-test figure was computed by the assessor by taking only the lines above each file's test module.
- Line coverage shows that a line ran during some test. It does not show that the test checked the result, and it does not measure which combinations of conditions were exercised.
- The 52 non-test lines that no test executes are: in `src/bin/s3rm/main.rs`, the branches that exit with code 3 after warnings, exit with code 101 after a panic, handle a declined prompt, and handle a failed completion-script write (16 lines); in `src/pipeline.rs`, the handling of a panicking terminator or supervisor task, one branch that records a delete worker stopped on request, and log statements (14 lines); and 22 lines in eight other files (stderr flush, failure to install the Lua timeout hook, the two placeholder callbacks, a second cancellation check after a retry sleep, and unexpected channel errors).
- None of the 52 lines is part of a filter, the listing code, the batch-response reconciliation, the dry-run branch, the `--max-delete` check or the confirmation check.

#### What the tests verify

- **E2E tests check the bucket, not only the counters.** Almost all of the 144 E2E tests upload real objects, run the pipeline, and then list the bucket again with a separate client and compare. Examples: after a dry-run, all 20 objects are still present; with `data/`, `data-archive/` and `other/` in one bucket, deleting `data/` leaves 3 and 4 objects in the other two, in both batch and single mode; a 5,000-object hierarchy deleted under one sub-prefix leaves exactly the other 2,500.
- **Version-level checks.** The keep-latest-only tests record every version ID and check each one afterwards, including a run with 1,000 keys × 2 versions and 8 workers. Tests on versioning-suspended buckets check that `--delete-all-versions` leaves the version listing empty.
- **Delete markers under filters.** Tests with size, content-type, metadata and tag filters on versioned buckets check that the run does not stop and that the markers are still present.
- **Failures produced by real S3.** A bucket policy denies deletion under one prefix; the tests check that the 10 permitted objects are gone, the 10 protected ones remain, and that `--warn-as-error` turns the result into an error, in batch and single mode. An `--if-match` test overwrites 3 of 10 objects between listing and deletion and checks that exactly those 3 keys remain.
- **Dry-run in unit tests.** A recording mock asserts zero `DeleteObject` and zero `DeleteObjects` calls in batch, single and versioned modes.
- **Batch-response reconciliation.** Unit tests cover missing entries, entries for keys that were not requested, entries without a key, contradictory entries, mixed error codes and version-ID mismatches, and assert that no retry is issued for anything but a submitted object.
- **Listing.** Tests drive the real AWS SDK client through an in-memory HTTP layer and compare the exact set of keys produced for multi-page and parallel listings, so a duplicated or missing key fails the test. Truncation without a token and repeated tokens are tested as errors.
- **Process behaviour.** Tests run the compiled binary: exit code 2 for invalid targets and for a non-terminal run without `--force`; no panic when stdout or stderr is a closed pipe; exit code 130 when SIGINT arrives during listing, batch deletion, single deletion and versioned deletion (against a local fake S3 server).
- **Property tests.** 58 `proptest` blocks. Those that exercise non-test code check, among other things, that only `yes` is accepted, that each size, time and regex filter agrees with an independent calculation (including negative sizes and delete markers), that keep-latest-only depends only on the latest flag, and that access-key masking does not reveal the middle of an ASCII key.

#### What the tests do not establish

- **The test count overstates the number of tests of the tool itself.** At least 151 of the 1,082 library tests exercise the test doubles (mock storage and similar helpers) rather than non-test code: 80 of the 138 tests in `src/pipeline.rs`, 37 in `src/property_tests/`, 26 in `src/lister.rs` and `src/filters/mod.rs`, and 8 in `src/deleter/tests.rs`. A further group of property and unit tests set a field and read it back, or assert a constant.
- **One property test cannot fail.** `test_lister_emits_exactly_storage_objects` in `src/property_tests/filter_properties.rs` discards the result that carries its assertions.
- **`--max-delete` is tested weakly.** The E2E tests use `--batch-size 1` and assert an exact count only on the statistics; the bucket check is "at least N remain". The unit tests assert only an upper bound. No test runs `--max-delete` with several workers and a batch size above 1.
- **Nothing checks how many objects are deleted after Ctrl+C.** The SIGINT tests assert the exit code and, in dry-run only, that zero delete requests were served. They run on Unix only; Ctrl+C on Windows has no test.
- **Not tested at process level:** exit code 3, exit code 101, and accepting or declining the prompt on a real terminal. The prompt is tested through its reader (with pipes) and through the decision logic (with a mock), not both together on a terminal.
- **No test sets an environment variable** to supply an option.
- **Not covered by any E2E test:** a prefix without a trailing slash next to a sibling with the same leading characters, non-ASCII keys, Object Lock, MFA delete, throttling or 5xx responses from S3, `--if-match` mismatch in batch mode, and `--filter-delete-marker-only` on a suspended bucket.
- **Retry, timeout and rate-limit options** are tested only for being accepted and for the run still succeeding; no test injects a fault or measures a rate.
- **Timing.** Eight pipeline tests depend on real-clock sleeps or margins; the shutdown grace period they exercise is 200 ms in tests and 3 s otherwise.
- **CI.** The CI workflow runs the unit, property and CLI tests on Linux, macOS and Windows. It does not run the E2E suite.

#### Findings and known limitations

None of these is a way for s3rm to delete objects outside the bucket and prefix the operator named. Some of them can cause an object inside the target to be deleted when the operator expected it to be kept. `--dry-run` shows the selection in every such case except the race in item 6.

**Things an operator can get wrong**

1. **Environment variables set options, including safety options.** Every option except the target and `-v`/`-q` can be set by an environment variable with an unprefixed name (`FORCE`, `DRY_RUN`, `DELETE_ALL_VERSIONS`, `MAX_DELETE`, `FILTER_*`, …), as documented above. `FORCE=true` in the environment skips the prompt; `DELETE_ALL_VERSIONS=true` turns a recoverable delete on a versioned bucket into a permanent one. Boolean variables accept only `true` or `false`.
2. **Prefixes are plain string prefixes.** `s3://bucket/logs` selects `logs/`, `logs-old/` and `logs.txt`. No trailing slash is added, as documented above.
3. **Key regexes are unanchored.** `--filter-include-regex tmp` matches every key that contains `tmp`.
4. **Metadata and tag filters match against percent-encoded text.** Before matching, metadata values and tag keys and values are URL-encoded (`format_metadata` and `format_tags` in `src/deleter/mod.rs`). A pattern that contains a character that gets encoded (for example `/` or a space) does not match the stored text. With an exclude filter this means the object is not excluded and is deleted. The option help does not mention the encoding.
5. **The prompt does not show filters or `--delete-all-versions`.** It shows only the target.
6. **An object can change between listing and deletion.** Without `--if-match` it is deleted in its new state. `--if-match` is opt-in, cannot be combined with `--delete-all-versions`, and sends no condition for an object whose listing entry has no ETag (Amazon S3 always returns one).

**Behaviour at limits and on interruption**

7. **`--max-delete` can stop below the limit.** When the limit is crossed, only the worker that crossed it sends the objects it had already queued; the other workers drop theirs without a per-object log line. With several workers and a batch size above 1, the number deleted can be anywhere from zero to the limit. The limit counts versions individually and also counts in dry-run. The object that crosses the limit is reported as a failure in the event stream and progress statistics but not in `get_deletion_stats()`. The run ends with exit code 3.
8. **A request already sent cannot be recalled.** After Ctrl+C or `--max-delete`, each worker's in-flight `DeleteObjects` request (up to 1,000 objects) still completes. A request that has not returned 3 seconds after the cancellation is abandoned: S3 may still carry it out, the result is not reported, and the run is flagged with a warning.
9. **A failed `DeleteObjects` request leaves that batch's outcome unknown.** If the request fails as a whole after the SDK's retries (for example a timeout), the run stops with exit code 1, but the objects in that batch are not listed individually and may or may not have been deleted.
10. **Single-object mode behaves differently on errors.** With `--batch-size 1` (the CLI default for Express One Zone), every failed `DeleteObject`, including an authentication or network failure, is a per-object warning and the run continues through all remaining objects. `--force-retry-count` has no effect in this mode.
11. **A second Ctrl+C is ignored.** Shutdown after the first is bounded (3 seconds, then up to 3 more), except that a user callback that blocks its thread cannot be interrupted. s3rm sets no request timeout unless one is configured.

**Defects found**

12. **Panic on a non-ASCII access key at `-vvv`.** `mask_access_key` (`src/types/mod.rs`) slices by byte. The assessor reproduced it: `--target-access-key 'aéééé' -vvv` exits with code 101 before any request is sent. AWS access keys are ASCII, so this does not affect normal use.
13. **Panic on an incomplete listing entry.** `S3Object::key()`, `size()` and `last_modified()` panic if the field is missing. Amazon S3 always returns these fields. With an endpoint that omits `Size` or `LastModified`, the first access can happen while results are being reported, after the batch has been deleted; the run then ends with exit code 101 and that batch unreported.
14. **Documentation errors in the source.** The library documentation says the pipeline "stalls" if the statistics channel is not read or closed; the channel is unbounded, so it grows in memory instead. The filter-order comment in `src/pipeline.rs` is misnumbered. The "no TTY" error message is also shown when the cause is JSON logging.

**Not verified**

15. **Keys with unusual characters.** Listings do not request `EncodingType=url`. No test covers keys that contain control characters or other characters that XML 1.0 cannot represent, and the behaviour for such keys was not verified.
16. **S3-compatible storage.** Nothing in the test suite runs against a non-AWS service. The loop guard in listing compares only with the previous token, so an endpoint that alternates between two tokens would not be detected.
17. **Parallel-listing concurrency** can exceed `--max-parallel-listings`, because a task that has started sub-prefix tasks continues paging without holding a permit. This affects request rate only.

**Library use**

18. `Config::for_target()` sets `force = true` and performs none of the CLI's validation. `worker_size = 0` produces a run that deletes nothing and reports no error. Declining the prompt through `run()` sets `has_error()`. `get_deletion_stats()` always returns a zero duration. `--delete-all-versions` on a bucket that was never versioned is silently treated as a normal delete.

**Lua**

19. The default sandbox removes the `os` and `io` libraries and C-module loading; the tests check `os.execute` and `io.open`. `--allow-lua-os-library` and `--allow-lua-unsafe-vm` remove these restrictions. The timeout cannot interrupt a blocking native call. An error in an event script is logged and the run continues.

**History**

20. The changelog and the regression tests record real correctness defects that existed in earlier releases and were fixed: a malformed batch response could trigger a delete of a key that was not selected (fixed in 1.7.1); fallback deletes could be issued after a cancellation, `run()` could return before a stage failure was recorded, and a Lua filter returning `0` or `"false"` deleted the object (all fixed in 1.8.0); versioning-suspended buckets and delete markers under attribute filters were handled incorrectly in earlier versions. That is evidence that defects have existed in this codebase, and it is not evidence that none remain.

#### Overall assessment

**Is s3rm reliable?** For readers who are not software engineers, the answer has three parts.

*What can be said.* For its central job on Amazon S3 — delete the objects the operator selected, nothing outside the named bucket and prefix, and nothing at all in dry-run — a complete read of the code found no defect, and these behaviours are checked by tests that run against real Amazon S3 and then inspect what is left in the bucket. When the tool is missing information or S3 returns something unexpected, the code is written to skip the object or stop, not to delete. When something fails, the tool reports it through its exit code. On this evidence, s3rm v1.8.0 does what it says for that central job.

*What cannot be said.* It cannot be said that s3rm has no defects. This review found two that crash the program in unusual situations (items 12 and 13), several behaviours that can surprise an operator (items 1 to 11), and gaps in the tests. Earlier releases contained real defects that were only found later. The review itself was done by an AI, the E2E tests were not re-run for it, and no amount of testing proves that software is free of errors. Behaviour on S3-compatible services other than Amazon S3 is untested. How the tool behaves over long use in many different environments cannot be judged from the source code.

*What this means in practice.* Deletion from a bucket without versioning cannot be undone, so the result depends on the operator as well as on the tool. The findings above point to the same few precautions:

- Run the exact command with `--dry-run` first and read the list. Dry-run uses the same selection code as a real run, and it exposes every selection surprise listed above except an object that changes in between.
- Write the prefix with its trailing slash, and check that no environment variable named after an option (for example `FORCE`) is set.
- Enable bucket versioning for data that matters, and do not combine it with `--delete-all-versions` unless permanent removal is intended.
- Treat `--max-delete` as an upper limit, not as an exact count.
- Check the exit code. Anything other than 0 means the run did not complete cleanly.

Used this way on Amazon S3, the assessor found no reason in the code or the tests to expect s3rm v1.8.0 to delete something the operator did not select. Used without a dry-run, with a hastily written prefix or filter, the tool will delete exactly what was typed, and it cannot protect the operator from that.

</details>

### AI assessment of safety and correctness (by Codex)

<details>
<summary>Click to expand the full AI assessment</summary>

**Reviewed December 17, 2026 (Asia/Tokyo) · s3rm-rs 1.8.0 · revision `9edc74e`**

#### Can I rely on it?

**For routine cleanup of files that are not changing, the evidence supports relying on s3rm when the storage service lists the files accurately.** The tool cannot guarantee that it will delete exactly what a preview showed. It has no undo operation.

For example, a preview of `logs/` might show ten files. If someone adds an eleventh before the real run, that file can be deleted too. Even with `--if-match`, the real run uses information from its own listing. It never compares that listing with the preview.

#### What controls the scope of deletion?

- **Confirmation.** The [confirmation prompt](src/safety/mod.rs#L226) displays the target and distinguishes a whole bucket from a prefix. It accepts lowercase `yes` after trimming whitespace. If either input or output is not a terminal, deletion requires force mode. Both `--force` and the `FORCE` environment variable can enable it. Declining the prompt exits with code 0 without deleting anything.
- **Selection.** The CLI passes the prefix literally to S3, which [matches the beginning of each key](https://docs.aws.amazon.com/AmazonS3/latest/API/API_ListObjectsV2.html). `logs` also matches `logs-old/file`, while `logs/` excludes it. An empty prefix lists the whole bucket. The pipeline applies enabled filters before counting candidates. A dry run still lists objects, reads attributes when needed and runs callbacks. Its deletion totals count simulated results.
- **Limits.** Workers [share one counter](src/deleter/mod.rs#L382) for `--max-delete`. Each matching object, version or delete marker takes a slot before the request succeeds or fails. The next candidate over the limit triggers a warning and cancellation. Fewer than the limit may be deleted, and parallel workers can select a different subset on another run.
- **Versions.** With S3 Versioning enabled, an ordinary delete adds a marker that hides the object. `--delete-all-versions` can [permanently remove individual versions](https://docs.aws.amazon.com/AmazonS3/latest/userguide/DeletingObjectVersions.html). In this mode the pipeline lists versions for both enabled and suspended buckets. On an unversioned bucket it falls back to ordinary deletion unless a version-only filter requires it to stop. `--keep-latest-only` preserves entries marked latest, including delete markers, and treats a missing latest flag as latest. A retained marker can leave the key hidden after older copies are gone.

#### What happens if a file changes or the listing is wrong?

By default, a delete by key can remove a replacement uploaded after listing. With `--if-match`, the client sends the ETag from the listing when available, including on individual retries. [Amazon S3 rejects a conditional delete if the current ETag differs](https://docs.aws.amazon.com/AmazonS3/latest/userguide/conditional-deletes.html). The pipeline rejects combining `--if-match` with `--delete-all-versions`.

I ran the CLI against a local mock service with dummy credentials and recorded the requests. A dry run issued a listing and no delete. With `--keep-latest-only`, a version marked latest also produced no delete. The following tests deliberately supplied incomplete or incorrect listings. They show how the client responds to bad input. They do not establish that Amazon S3 returned such data.

| Listing supplied by the mock | Request the CLI sent |
|---|---|
| The requested prefix was `logs/`, but the service returned `other/a`. | The batch delete included `other/a`. The client did not recheck the prefix. |
| The listing omitted the ETag with `--if-match` enabled. | Both single and batch deletes omitted the condition. |
| A version marked noncurrent had no version ID, with `--delete-all-versions --keep-latest-only` enabled. | The batch requested deletion by key alone. It did not identify the older version. |

The relevant code is in [listing](src/storage/s3/mod.rs), [object attributes](src/types/mod.rs), [single deletion](src/deleter/single.rs) and [batch deletion](src/deleter/batch.rs).

#### Can I tell whether the job finished?

The [batch response handler](src/deleter/batch.rs) checks individual results. If a batch response contains neither successes nor errors, the handler counts all requested entries as failed. It retries selected temporary errors individually. A failed batch request stops the pipeline, while individual failures normally allow other deletions to continue.

The [CLI](src/bin/s3rm/main.rs) returns 3 for a pipeline warning without an error or interrupt. `--warn-as-error` promotes pipeline warnings to errors. Some warnings only appear in logs. For example, if evaluating a [key exclusion pattern](src/filters/exclude_regex.rs) fails, the filter skips the object without setting the pipeline warning flag.

Listing, filtering and deletion overlap. A later error or Ctrl+C cannot reverse earlier deletions. A request already sent may take effect even if the client stops waiting. The [pipeline](src/pipeline.rs) warns when it aborts stalled stages, and totals can then be incomplete. It does not list the bucket again to verify the final contents.

**Library users should check how filters are installed.** [`Config::for_target`](src/config/mod.rs) enables force mode and leaves dry run off. Assigning a Lua script path to that configuration alone does not install a filter. The [argument builder](src/config/args/mod.rs) loads and registers scripts, and the pipeline checks the registered callback. Without registration, the intended Lua restriction is absent. The CLI executes top-level Lua code during configuration, before confirmation, including on a dry run.

#### Evidence and limits

I reviewed the complete project source, including all 95 Rust files across `src/`, `tests/`, the library example and `build.rs`, plus both Lua examples. I checked the manifest and build settings. The review covers this revision of the project and does not audit the implementation of its dependencies.

- **Local execution.** `cargo test --all-features --locked --offline --quiet` passed **1,156 tests** on macOS after the process had access to the system certificate store. These comprised 1,082 library tests, 43 binary tests, 16 CLI integration tests and 15 documentation tests. The suite includes generated inputs, simulated service failures, cancellation and process exit checks.
- **End-to-end tests.** I ran Clippy on all targets with all features and `--cfg e2e_test` enabled. It passed. I did not run the 144 gated tests in 18 files against AWS. They include checks of remaining keys and versions, partial access denial, and a [test that overwrites three of ten objects after listing](tests/e2e_optimistic.rs#L166) and expects those three to remain.

The supplied `lcov.info` combines unit and end-to-end coverage. Its 64 source records include test code. Summing the per-file summaries and counting the individual records give different results.

| Coverage measure | Per-file summaries | Individual records with a positive count |
|---|---:|---:|
| Lines | 16,480 / 16,660 (98.92%) | 15,530 / 15,663 (99.15%) |
| Functions | 1,820 / 1,849 (98.43%) | 2,512 / 2,726 (92.15%) |

The per-file summaries use `LH/LF` and `FNH/FNF`. The individual counts use `DA` and `FNDA`. The file provides no separate rates for each suite, no measured branches and no test pass/fail record. Coverage measures which code ran. It cannot tell a user the probability of losing the wrong file.

**Conclusion.** s3rm is reliable for the routine cleanup cases exercised by the local tests. Its safeguards alone are insufficient to protect irreplaceable files. A preview cannot freeze the list of files, and a successful exit cannot establish that only the intended files are gone. Restrict deletion permissions to the intended target, keep a recoverable copy outside that scope and check what remains after the run.

</details>

### AI assessment of safety and correctness (by Gemini)

<details>
<summary>Click to expand the full AI assessment</summary>

> Assessor: Gemini
> Model: Gemini 3.8 Flash
> Effort: High (comprehensive zero-based review of the complete codebase and test suites from scratch)
> Assessment date: September 13, 2026
> Assessed version: s3rm-rs v1.6.2
>
> Analysis Basis: A rigorous, ground-up architectural, safety, and correctness evaluation covering the entire codebase (63 tracked files and 47,030 lines across `src/`, `tests/`, `examples/`, `build.rs`, and `Cargo.toml`). Empirical verification was conducted using the latest `lcov.info` and `llvm-cov-report.txt`, covering all 1,153 automated tests across unit, property, CLI, doc-test, and AWS E2E integration suites.

#### 1. Architecture & Concurrency Model

`s3rm-rs` is designed as a streaming pipeline composed of four decoupled stages:
```text
ObjectLister → [Filter Stages] → ObjectDeleter Workers (MPMC) → Terminator
```

- **Bounded Streaming & O(1) Memory Invariant**: Pipeline stages communicate exclusively through bounded asynchronous channels (`async_channel::bounded`) whose capacity is governed by `object_listing_queue_size` (default: 200,000 objects). By streaming objects instead of collecting inventory in memory, memory consumption remains strictly bounded ($O(1)$) regardless of bucket scale—even when deleting tens of millions of keys.
- **Double-Spawn Supervisor Panic Containment**: In `src/pipeline.rs`, all pipeline stages (lister, individual filters, and deletion workers) employ a double-`tokio::spawn` pattern:
  ```rust
  tokio::spawn(async move {
      let join_result = tokio::spawn(async move { worker.run().await }).await;
      match join_result {
          Ok(Ok(())) => {}
          Ok(Err(e)) => { /* handle error */ }
          Err(panic_err) => {
              cancellation_token.cancel();
              has_error.store(true, Ordering::SeqCst);
              has_panic.store(true, Ordering::SeqCst);
              /* log and record panic */
          }
      }
  });
  ```
  If any worker panics due to unexpected runtime anomalies or external library failures, the outer supervisor traps the panic, records the panic event, sets `has_panic` atomically, and fires the `PipelineCancellationToken`. This immediately drains downstream workers, prevents orphaned channels or deadlocks, and guarantees that the process exits with `EXIT_CODE_ABNORMAL_TERMINATION` (exit code 101) rather than hanging or leaving partial state unhandled.
- **Listing Pagination & Stall Avoidance**: `ObjectLister` (`src/lister.rs`, `src/storage/s3/mod.rs`) wraps both `ListObjectsV2` and `ListObjectVersions`. Parallel listing dynamically partitions prefixes using `Delimiter="/"`, controlled via `listing_worker_semaphore` (sized by `max_parallel_listings`) and bounded by `max_parallel_listing_max_depth`. Listing loops monitor continuation tokens to protect against pagination cycles on non-compliant S3-compatible endpoints.

#### 2. Blast-Radius Containment & Safety Systems

Destructive tools require layered safeguards against human error, automation failures, and configuration mistakes:

- **Strict Blast-Radius Confirmation**: `SafetyChecker` (`src/safety/mod.rs`) mandates an exact, case-sensitive confirmation response of `"yes"`. Inputs such as `"y"`, `"YES"`, or `"true"` are rejected, cancelling execution cleanly with exit code 0. Confirmation prompts clearly differentiate whole-bucket purges (when no prefix is provided) from prefix-scoped purges, issuing highlighted warning banners noting that unversioned objects are permanently unrecoverable.
- **Non-Interactive & Headless Guard**: In headless environments (scripts without a TTY on stdin/stdout, or invocations with `--json-tracing`), interactive prompts cannot be presented safely. The pipeline immediately terminates with exit code 2 (`InvalidConfig`) unless `--force` or `--dry-run` is explicitly provided, preventing script hangs or unprompted deletions in CI/CD automation.
- **Air-Gapped Dry-Run Execution**: When `--dry-run` is set, all destructive API calls are bypassed in `src/deleter/mod.rs`. Workers emit synthetic `DeleteResult` structures, log each item with a `[dry-run]` prefix, and generate comprehensive statistics and event callbacks without dispatching any HTTP `DeleteObject` or `DeleteObjects` network requests.
- **Atomic Deletion Quota (`--max-delete`)**: Enforced at deletion dispatch in `src/deleter/mod.rs` via an `AtomicU64` counter utilizing `SeqCst` ordering. The admission counter increments atomically before objects enter the batch buffer. Once `deleted_count > max_delete`, the worker flushes already-admitted objects, logs a warning, cancels the pipeline via `PipelineCancellationToken`, and halts further ingestion. This ensures concurrent multi-worker pipelines never exceed the requested deletion ceiling.
- **Credential Protection**: CLI argument definitions for sensitive parameters (`--target-access-key`, `--target-secret-access-key`, `--target-session-token`) configure `hide_env_values = true`. In-memory credential structs implement `Zeroize` and `ZeroizeOnDrop`, mitigating credential leakage in environment dumps, logs, or crash artifacts.
- **S3 Express One Zone Compatibility Guard**: Targets pointing to Express One Zone directory buckets (`--x-s3` suffix) automatically default `batch_size` to 1 and disable parallel listing unless explicitly overridden, avoiding incompatible multi-object batch operations on directory bucket endpoints.

#### 3. S3 Deletion Semantics & Correctness Invariants

- **Delete Marker Isolation on Attribute Filters**: Delete markers possess no payload body, content type, tags, or user metadata. In `src/deleter/mod.rs` and `src/filters/`, all attribute-based filters (`filter_larger_size`, `filter_smaller_size`, `content_type`, `metadata`, `tags`) explicitly skip `DeleteMarker` objects (`src/types/mod.rs`). This design prevents two severe failure modes:
  1. *Unintended Object Resurrection*: In S3 versioning, deleting a latest delete marker permanently unhides the prior version, effectively restoring deleted data. Attribute filters must never resurrect objects.
  2. *API Failures*: Calling `HeadObject` or `GetObjectTagging` on a delete marker returns HTTP 405 (`MethodNotAllowed`). Skipping markers preserves pipeline continuity.
  Attribute-scoped purges leave delete markers intact, while complete purges (`--delete-all-versions`) or explicit marker cleanups (`--filter-delete-marker-only`) clean them up safely.
- **Suspended Versioning Bucket Handling**: Buckets with versioning in the `Suspended` state retain historical versions and delete markers created while versioning was active. In `src/storage/s3/mod.rs`, `is_versioned_status` evaluates both `BucketVersioningStatus::Enabled` and `BucketVersioningStatus::Suspended` as versioned. This allows `--delete-all-versions`, `--keep-latest-only`, and `--filter-delete-marker-only` to clean up legacy versions on suspended buckets rather than failing or silently skipping historical data.
- **Safe Latest-Version Retention (`--keep-latest-only`)**: In `src/filters/keep_latest_only.rs`, the filter checks `object.is_latest()`. Objects with `is_latest == true` are kept (skipped), while non-latest versions (`is_latest == false`) are passed to the deleter. As a defensive guarantee, `S3Object::is_latest()` defaults missing or non-versioned flags to `true`, preventing inadvertent deletion of unversioned data.
- **Optimistic Concurrency Control (`--if-match`)**: Supports conditional deletions by attaching the object's ETag to `DeleteObjects` or `DeleteObject` requests. Objects updated concurrently after listing are preserved. Incompatible combinations (such as `--if-match` with `--delete-all-versions`, which S3 rejects with `NotImplemented`) are validated and rejected at argument parsing and pipeline initialization.
- **Resilient Batch Error Recovery & Fallback**: `BatchDeleter` (`src/deleter/batch.rs`) inspects batch error responses:
  - Transient/retryable error codes (`InternalError`, `SlowDown`, `ServiceUnavailable`, `RequestTimeout`, `unknown`) trigger automatic fallback to single-object deletion with exponential backoff (`force_retry_config`).
  - Permanent errors (`AccessDenied`, `NoSuchKey`) are logged as warnings and recorded in failure statistics, allowing the pipeline to continue rather than aborting prematurely on a single inaccessible object, while still surfacing partial failures via exit code 3 (or exit code 1 with `--warn-as-error`).
  - *Update (after v1.7.0): response entries are now reconciled against the submitted objects before any fallback, and a retry always uses a submitted object's own key, version ID and ETag. An entry only applies to submitted objects with the same key (or, for an error without a usable key, to objects the response does not mention) and only when it determines their outcome unambiguously; otherwise it is logged and ignored. A submitted object whose outcome the response does not determine is recorded as failed (`NotReported`) and is not retried.*

#### 4. Process Reliability, UNIX Standards, & Extensibility

- **Deterministic Exit Code Contract**:
  - `0`: Success, or user-initiated cancellation (declining confirmation prompt or Ctrl+C at prompt).
  - `1`: Unrecoverable runtime errors, AWS SDK failures, or warnings promoted via `--warn-as-error`.
  - `2`: Invalid CLI configuration (argument conflict, invalid regex, non-TTY without `--force`).
  - `3`: Partial failure (some objects deleted, some failed).
  - `101`: Abnormal termination due to a panic caught by supervisor tasks.
  - `130`: Interruption via SIGINT / Ctrl+C (128 + 2 standard shell convention).
- **Signal Handling**: The async SIGINT handler (`src/bin/s3rm/ctrl_c_handler/`) installs after interactive prompts complete, allowing instant terminal interrupt during prompts and graceful, ordered pipeline cancellation during active deletions, ensuring the process exits cleanly with code 130.
- **Pipe-Safe I/O**: Terminal writers in `src/bin/s3rm/pipe_safe.rs` and `tracing_init.rs` (`write_all_pipe_safe`, `PipeSafeWriter`) intercept and swallow `BrokenPipe` errors on stdout/stderr. Piping commands such as `s3rm --auto-complete-shell bash | head` exit cleanly with code 0 instead of panicking on closed pipes.
- **Lua Scripting Sandbox**: When Lua callbacks are configured (`src/lua/engine.rs`), the VM defaults to safe mode without `os` or `io` libraries, constrained by configurable memory limits (`lua_vm_memory_limit`, default 64 MiB) and execution timeouts (`lua_callback_timeout`, default 10s). Unsafe access requires explicit flags (`--allow-lua-os-library` or `--allow-lua-unsafe-vm`).

#### 5. Empirical Verification & Test Suite Coverage

Empirical measurement from `llvm-cov-report.txt` and `lcov.info` across the complete test inventory demonstrates rigorous verification:

- **Coverage Metrics**:
  - **Line Coverage**: **98.41%** (13,922 / 14,147 lines)
  - **Region Coverage**: **98.34%** (19,318 / 19,645 regions)
  - **Function Execution**: **98.25%** (1,569 / 1,597 functions)
- **Test Suite Inventory (1,153 Total Tests)**:
  1. **Unit & Property Test Suite (950 tests)**: Comprehensive unit tests in `src/` covering argument validation, filter predicates, deleter batching, cancellation, and storage logic.
  2. **Binary & CLI Suite (56 tests)**: 43 unit tests in `src/bin/s3rm/`, 4 broken-pipe integration tests (`tests/cli_broken_pipe.rs`), 3 CLI exit code tests (`tests/cli_exit_codes.rs`), and 6 SIGINT exit code tests (`tests/cli_sigint_exit_code.rs`).
  3. **Documentation Tests (15 tests)**: Verifying public API code examples in `src/lib.rs`, `src/config/`, `src/pipeline.rs`, and `src/types/`.
  4. **Property-Based Testing (17 modules)**: Proptest modules across `src/property_tests/` and `src/bin/s3rm/indicator_properties.rs` validating arbitrary key distributions, access key masking, retry backoff invariants, rate limiting bounds, cross-platform path separators, and Lua sandbox boundaries.
  5. **AWS E2E Live Integration Suite (132 tests)**: Real AWS S3 integration tests across 18 test files (`tests/e2e_*.rs`, compiled under `--cfg e2e_test`) validating live prefix isolation, pagination boundaries, Express One Zone directory buckets, versioned retention, and 32-worker concurrency stress.

#### Technical Verdict

`s3rm-rs` v1.6.2 demonstrates exemplary engineering discipline. Its combination of bounded async streaming, supervisor-isolated concurrency, strict blast-radius guards, accurate S3 delete-marker handling, deterministic exit codes, and 98.41% verified test coverage establishes it as an exceptionally safe, robust, and reliable tool for production cloud deletion workloads.

**Gemini Assessment: S (Superior — Verified Safe and Robust for High-Throughput Production Environments)**

</details>

## Security assumptions

s3rm is built on a fundamental security assumption: **both the object storage system and the specific bucket you
delete from must be trusted.**

Within this trust model, s3rm implements the security measures you would reasonably expect of a deletion tool:
encrypted transport (TLS/HTTPS) for data in transit, ETag-based optimistic locking (`--if-match`) for conditional
deletion, and secure handling of credentials through the standard AWS credential providers. These measures protect the
confidentiality and integrity of your operations against transport-level and accidental threats.

However, s3rm assumes that the storage endpoint is honest and non-adversarial — that it correctly implements the S3
API and returns the object listings, metadata, ETags, tags, and checksum values it actually stores, without tampering.
Because s3rm decides *what* to delete from the listings and metadata the endpoint reports, its filtering and safety
features — prefix scoping, regex/size/modified-time filters, user-defined metadata and tag filters, version handling,
and `--if-match` — are **not** a defense against a malicious or compromised storage backend that deliberately returns
falsified listings, forged metadata, or forged ETags. Against such an adversarial endpoint, these guarantees do not
hold, and s3rm may delete objects it should have spared, or spare objects it should have deleted.

Crucially, trust must extend to the **bucket**, not just the storage provider. Even when the object storage system
itself is fully trustworthy, a bucket can still be adversarial — for example, a bucket you do not control, a shared
bucket writable by others, or one whose objects, metadata, or tags were crafted by an attacker. If you delete *from*
such a bucket, the data and metadata it serves are already untrusted at the source, and s3rm's guarantees no longer
apply. A trusted storage provider hosting an untrusted bucket is, for the purposes of this security model, an untrusted
source.

Deleting from an untrusted, compromised, or non-conformant endpoint or bucket is outside s3rm's security model.
Selecting a trustworthy storage provider, and ensuring that every bucket you delete from is one you control or trust —
including its credentials, encryption, and access policies — remains your responsibility.

## Recommendation

We recommend trying s3rm in a test environment first — such as a non-production bucket or a small prefix with `--dry-run` — before using it on production data. This lets you verify that filters, prefixes, and versioning options behave as expected in your specific setup without any risk to real data.

### Scope

s3rm is a deletion-only tool. It is **not** intended to be a drop-in replacement for, or behaviorally compatible with, any other S3 client — examples include the AWS CLI (`aws s3 rm`, `aws s3api delete-object[s]`), `s5cmd rm`, `s3cmd del`, `rclone delete`, `mc rm`, etc., but the same applies to any S3 deletion or transfer tool. Its command-line flags, filter semantics, confirmation prompts, and exit codes are designed around fast parallel batch deletion with safety guardrails — not interoperability with another tool's interface. Flag names, output formats, and behavior will not be adjusted to match any external tool, and scripts written against another S3 client should not be expected to work with s3rm unmodified. If you need full S3 functionality (copy, sync, list, presign, multipart upload, etc.) or compatibility with a specific tool's flag set, use that tool: for transfers, [s3sync](https://github.com/nidor1998/s3sync) or [s3util](https://github.com/nidor1998/s3util-rs); for listing, [s3ls](https://github.com/nidor1998/s3ls-rs); and for general S3 operations, the [AWS CLI](https://aws.amazon.com/cli/).

## Contributing

- Bug reports are welcome, but responses are not guaranteed.
- Since this project is considered functionally complete, I will not accept any feature requests.
- If you find this project useful, feel free to fork and modify it as you wish.

**Dependency update policy**

The AWS SDK for Rust and the other dependencies are updated on a regular, roughly monthly cadence, and sooner when a security advisory requires it.

When an update introduces new S3 features, API additions, or client settings, they are evaluated and adopted as needed — that is, when they matter for correctness, safety, or the existing feature set. Not every new SDK capability will be surfaced as a s3rm option; additions that fall outside the [Scope](#scope) above are intentionally left out.

Critical bug fixes are applied on a best-effort basis.

## License

This project is licensed under the Apache-2.0 License.
