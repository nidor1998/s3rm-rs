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
    * [Quality verification (by AI self-assessment, v1.9.0)](#quality-verification-by-ai-self-assessment-v190)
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

s3rm automatically detects Express One Zone directory buckets (by the `--x-s3` bucket name suffix) and access points for directory buckets (by the `--xa-s3` name suffix) and adjusts its behavior:

- Parallel listing is disabled by default for Express One Zone, because parallel listing may return in-progress multipart upload objects in this storage class.
- You can re-enable parallel listing with `--allow-parallel-listings-in-express-one-zone` if your use case allows it.
- The `s3express:CreateSession` permission is included in the [required permissions](#s3-permissions).

```bash
s3rm s3://bucket-base-name--apne1-az4--x-s3/prefix/
s3rm s3://access-point-name--apne1-az4--xa-s3/prefix/
```

An [access point for directory buckets](https://docs.aws.amazon.com/AmazonS3/latest/userguide/access-points-directory-buckets.html) can also be specified by its ARN. s3rm uses only the access point name of the ARN, so specify the region as usual (e.g. `--target-region`).

```bash
s3rm s3://arn:aws:s3express:ap-northeast-1:000000000000:accesspoint/access-point-name--apne1-az4--xa-s3/prefix/
```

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
- **Configurable everything** — worker count (1 to 65,535), batch size (1 to 1,000), retry attempts, rate limiting, timeouts, parallel listing depth, and more. All options can be set via CLI flags, and most via environment variables.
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

> **Note on S3-compatible storage:** s3rm targets **Amazon S3** (including S3 Express One Zone) as its primary platform. S3-compatible (non-AWS) storage is supported on a **best-effort basis**: the `--target-endpoint-url` and `--target-force-path-style` flags are generally usable against such services (`endpoint_url` of the AWS CLI profile, or under `s3` in the `[services ...]` section the profile refers to, and `addressing_style = path` in the nested `s3` settings of the profile are honored as well), but they are not part of the official test matrix, so behavior can differ between services and change between releases. Features that depend on Amazon-S3-specific semantics may be unavailable or behave differently — notably conditional deletion (`--if-match`, see [Optimistic locking detail](#optimistic-locking-detail)), batch deletion via `DeleteObjects` (see [`--batch-size`](#--batch-size)), and object-version and delete-marker handling. Bug reports and questions about S3-compatible storage are welcome and will be looked at on a best-effort basis, but they are lower priority than Amazon S3 issues, fixes are not guaranteed, and problems that originate in the storage service itself belong with that service's operator.

Warning: You may need to specify `--target-force-path-style`.

```bash
s3rm \
  --target-endpoint-url https://minio.example.com:9000 \
  --target-force-path-style \
  --force \
  s3://my-bucket/data/
```

Instead of `--target-force-path-style`, path-style addressing can be set in the AWS CLI profile, as a nested `s3` setting (a top-level `s3.addressing_style = path` line is not read):

```ini
[profile minio]
s3 =
  addressing_style = path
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

Most options can also be set via environment variables. The environment variable name matches the long option name in `SCREAMING_SNAKE_CASE` with hyphens converted to underscores (e.g., `--worker-size` becomes `WORKER_SIZE`, `--aws-max-attempts` becomes `AWS_MAX_ATTEMPTS`, `--filter-include-regex` becomes `FILTER_INCLUDE_REGEX`).

Options whose names are too generic (`--dry-run`, `--force`, `--batch-size`, `--if-match`) are not read from environment variables, to avoid conflicts with variables set for other purposes. The target and `-v`/`-q` are also command-line only.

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

### Quality verification (by AI self-assessment, v1.9.0)

| Metric | Value |
|---|---|
| Production code | 9,302 lines of Rust (non-test code in `src/`, 71 source files) |
| Test code | 43,658 lines (4.69x production code) |
| Unit & property tests | 1,163 passing (1,104 lib + 43 binary + 16 CLI integration), 0 failing |
| Property-based tests (proptest) | 58 proptest macros across 21 test files |
| E2E integration tests | 144 tests across 18 test files, all verified against live AWS S3 |
| Total tests | 1,322 passing (1,163 unit/property + 144 E2E + 15 doc-tests), 0 failing |
| Code coverage (llvm-cov) | 98.93% lines, 98.47% functions |
| Static analysis (clippy) | 0 warnings |
| Dependency audit (cargo-deny) | advisories ok, bans ok, licenses ok, sources ok |
| Security review (Claude Code) | No issues found |
| Development | 724 commits, 99 PRs |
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
6. **Express One Zone.** A bucket name ending in `--x-s3`, or a directory-bucket access point name ending in `--xa-s3`, switches the CLI to single-object deletion and sequential listing and skips the versioning check.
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

> Assessment date: December 17, 2026
>
> Assessor: Gemini (Gemini 4 Neon, Google DeepMind)
>
> Assessed version: s3rm-rs v1.8.0 (commit `99d2ded`; all files outside `README.md` are unchanged from v1.8.0 on `main`)
>
> Scope: Complete, unsampled review of all 95 Rust source files (52,381 lines across `src/`, `tests/`, `examples/library_usage.rs`, and `build.rs`), both Lua example scripts (156 lines), `Cargo.toml`, `deny.toml`, `CHANGELOG.md`, and `.github/workflows/*`. Third-party crate implementations were not audited.
>
> How the work was done: All 49 production Rust source files in `src/` (9,130 non-test lines), the CLI integration tests, examples, manifests, and workflows were read directly line-by-line by the assessor. The remaining unit, property, and E2E test files were audited line-by-line across parallel read-only passes, and every reported defect or test bug was re-verified directly against the source code or reproduced locally. This is an AI assessment, not a formal proof or human audit.
>
> Local verification run: `cargo fmt --all --check`, `cargo clippy --all-features --all-targets -- -D warnings` (both standard and with `RUSTFLAGS="--cfg e2e_test"`), `cargo build --no-default-features`, `cargo test --all-features`, `cargo deny check`, and targeted CLI binary probes were executed locally on macOS. The 144 live-AWS E2E tests (`#[cfg(e2e_test)]`) were compiled and linted but **not executed** against AWS. Coverage figures were parsed directly from the repository's `lcov.info` (dated December 8, 2026); `lcov.report` was not present in the repository at the time of assessment.

#### 1. Quantitative Verification & Coverage

| Check | Result on v1.8.0 |
|---|---|
| Source size (`src/`, 71 files) | 39,507 lines total (9,130 production lines + 30,377 test lines) |
| Integration & E2E tests (`tests/`, 22 files) | 12,749 lines total |
| Library unit & property tests (`cargo test --all-features`) | 1,082 passed, 0 failed (requires system cert store access on macOS) |
| Binary unit tests | 43 passed, 0 failed |
| CLI subprocess tests (`cli_broken_pipe`, `cli_exit_codes`, `cli_sigint_exit_code`) | 16 passed, 0 failed |
| Doc-tests | 15 passed, 0 failed |
| Local test total executed | 1,156 passed, 0 failed |
| Live-AWS E2E tests (`tests/e2e_*.rs`, 18 files) | 144 `#[tokio::test]` functions; compiled and clippy-checked under `--cfg e2e_test`, not executed here |
| `cargo fmt --all --check` | Clean |
| `cargo clippy --all-features --all-targets -- -D warnings` (with & without `--cfg e2e_test`) | 0 warnings |
| `cargo build --no-default-features` | Built without errors |
| `cargo deny check` | `advisories ok, bans ok, licenses ok, sources ok`; warnings for 2 yanked crates (`serde` 1.0.229, `serde_core` 1.0.229), 12 duplicate transitive crates, and 1 unused `BSD-2-Clause` license entry |

**Coverage analysis (`lcov.info`, 64 instrumented `src/` files combining unit and E2E runs):**

| Metric | Hit / Total | Rate | Notes |
|---|---:|---:|---|
| Per-file summary lines (`LH/LF`) | 16,480 / 16,660 | 98.92% | Includes test code inside `src/` |
| Per-file summary functions (`FNH/FNF`) | 1,820 / 1,849 | 98.43% | Includes test code inside `src/` |
| Individual line records (`DA`, deduplicated by line) | 15,530 / 15,663 | 99.15% | Differs from `LH/LF` due to `llvm-cov` macro/instantiation accounting |
| Individual function records (`FNDA`) | 2,512 / 2,726 | 92.15% | Includes monomorphized / async state-machine functions |
| Production code only (unique `DA` lines excluding test files, `#[cfg(test)] mod` blocks, and 4 `#[cfg(test)]` helpers) | 3,703 / 3,755 | 98.62% | 52 uncovered production lines across 13 files |
| Branch coverage (`BRH/BRF`) | 0 / 0 | Not recorded | `lcov.info` contains no branch records |

The 52 uncovered production lines are concentrated in process-exit and rare error paths: `src/bin/s3rm/main.rs` (16 lines: exit-3, exit-101, declined-prompt message, completion-script write failure, `S3rmError::Cancelled` loop return, empty-error fallback), `src/pipeline.rs` (14 lines: terminator/supervisor panic handlers, cooperative stop branch, `is_cancelled_error` worker branch, unreachable guard, completion-event timeout log), `src/bin/s3rm/tracing_init.rs` (5 lines: `PipeSafeWriter::flush`), `src/lua/filter.rs` (4 lines: `set_global_hook` failure), the two disabled template callbacks (`src/callback/user_defined_*.rs`, 4 lines total), `src/deleter/batch.rs` (2 lines: post-sleep cancellation recheck), `src/deleter/mod.rs` (2 lines: non-closed channel error), and 1 line each in `ctrl_c_handler/mod.rs`, `indicator.rs`, `stage.rs`, `storage/s3/mod.rs`, and `types/mod.rs`. None of these 52 lines is inside a filter predicate, listing logic, dry-run gate, confirmation check, `--max-delete` admission check, or batch-response reconciliation.

Line coverage only records that a line executed during some test; it does not separate unit coverage from E2E coverage, measure condition combinations, or prove the absence of logic defects.

#### 2. Verified Safety and Correctness Mechanisms

Direct inspection of all production code confirmed the following properties for standard Amazon S3:

- **Target and key integrity (`src/config/args/mod.rs`, `src/storage/s3/mod.rs`, `src/deleter/`)**: The user-supplied prefix is passed verbatim to `ListObjectsV2` / `ListObjectVersions`. Returned keys are passed unchanged to `HeadObject`, `GetObjectTagging`, `DeleteObject`, and `DeleteObjects` — no code joins, strips, URL-decodes, or normalizes keys or prefixes. `?` and `#` in the bucket name are rejected (`src/config/args/mod.rs:92-95`, `src/types/mod.rs:458-462`).
- **Pre-deletion confirmation and headless guard (`src/safety/mod.rs:226-291`)**: Without `--force` or `--dry-run`, non-TTY stdin/stdout or `--json-tracing` exits with code 2 before listing. Interactive runs require trimmed exact lowercase `"yes"` (`src/safety/mod.rs:286`); any other input or EOF exits cleanly with code 0 and no API calls. Whole-bucket targets display a distinct warning.
- **Dry-run isolation (`src/deleter/mod.rs:661-686`)**: All three S3 deletion call sites (`src/deleter/single.rs:57`, `src/deleter/batch.rs:187`, `src/deleter/batch.rs:663`) are reachable only from the `else` branch skipped when `dry_run == true`. Listing, `GetBucketVersioning`, `HeadObject`, `GetObjectTagging`, and callbacks still run, so dry-run uses the same selection logic as live deletion. `--dry-run` and `--force` are mutually exclusive in the CLI.
- **Fail-closed filtering and delete-marker protection (`src/filters/`, `src/deleter/mod.rs`, `src/lua/filter.rs`)**: Size, mtime, key-regex, and keep-latest-only filters return `false` (keep) on missing config, negative sizes, timestamp conversion failures, regex runtime errors, or missing `is_latest` fields (`src/types/mod.rs:159-165`). Size, content-type, metadata, and tag filters explicitly skip `DeleteMarker` entries (`src/filters/larger_size.rs:46`, `smaller_size.rs:46`, `src/deleter/mod.rs:442,539`), avoiding both accidental object resurrection and HTTP 405 aborts. Lua `filter()` accepts only a boolean or `nil` (keep); any other return value aborts the pipeline with exit code 1 (`src/lua/filter.rs:133-142`).
- **Batch-response reconciliation and cancellation-safe retries (`src/deleter/batch.rs:148-247,453-618`)**: `reconcile()` groups requested objects and response entries by exact key, matches exact version IDs, ignores unrequested keys, marks mixed-code ambiguous errors as `Ambiguous` (no retry), and marks missing or contradictory entries as `NotReported` (no retry). Fallback `DeleteObject` retries always use the submitted object's own key, version ID, and ETag, check `cancellation_token` before every attempt and during sleep, and wait at most 1 second for an in-flight fallback after cancellation.
- **Listing loop guards (`src/storage/s3/mod.rs:459-508,788-835`)**: A truncated page with no continuation token / key marker, or a repeated token / marker pair, fails with an error rather than looping. Sub-prefix task errors or panics in parallel listing cancel the pipeline and return an error.
- **Versioning-suspended buckets (`src/storage/s3/mod.rs:863-869`)**: Both `Enabled` and `Suspended` statuses are treated as versioned so retained historical versions can be purged or pruned.
- **Stage supervision and exit codes (`src/pipeline.rs`, `src/bin/s3rm/main.rs`)**: Every stage is supervised and waited on before `run()` returns; `ReportingActivity` (`src/deleter/mod.rs:132-272`) lets delete workers finish reporting already-executed deletions after cancellation unless stalled for 3 seconds. Any aborted stage sets `has_warning` (exit code 3, or 1 with `--warn-as-error`). No code path was found where a listing failure, stage error, or deletion failure produces exit code 0.
- **Credential handling (`src/types/mod.rs:513-533`, `src/config/args/mod.rs:362-371`)**: `AccessKeys` implements `Zeroize`/`ZeroizeOnDrop` and redacts secrets in `Debug`; credential CLI flags use `hide_env_values = true`.

#### 3. Defects, Edge Cases, and Operational Risks Found

No code path was found that deletes objects outside the requested bucket and prefix on Amazon S3, or sends delete requests during `--dry-run`, after a declined prompt, or beyond `--max-delete`. The review identified the following concrete defects, edge cases, and documentation discrepancies:

**Defects and panics**

1. **Linux musl release binaries disable supervisor panic catching (`Cargo.toml:124-128`, `.github/workflows/cd.yml:100,194`)**: Both `linux-musl-x86_64` and `linux-musl-aarch64` release artifacts are built with `--profile release-min-size`, which sets `panic = "abort"`. Under `panic = "abort"`, a panic in any Tokio task immediately terminates the process via `SIGABRT` instead of unwinding into `DeletionPipeline`'s supervisor tasks — bypassing `has_panic`, exit code `101`, sibling worker cancellation, `PIPELINE_ERROR` events, and final summary reporting. (The glibc, macOS, and Windows releases use `[profile.release]` with `panic = "unwind"`.)
2. **Reproduced panic on non-ASCII access keys at `-vvv` (`src/types/mod.rs:538-552`)**: `mask_access_key` slices by byte offset (`&key[..4]`, `&key[key.len() - 4..]`). Running `s3rm --target-access-key 'aéééé' --target-secret-access-key dummy -vvv --dry-run s3://test-bucket/` panicked at `src/types/mod.rs:547` with exit code 101 before any network request. AWS access keys are ASCII, so this does not occur with standard AWS credentials.
3. **Panic on incomplete listing entries (`src/types/mod.rs:113-141`, `src/deleter/mod.rs:698-711`)**: `S3Object::key()`, `size()`, and `last_modified()` call `.expect(...)`. If an S3-compatible endpoint omits `Size` or `LastModified` and no size/mtime filter is active, `ObjectDeleter` executes the deletion first and then panics while logging and counting results, leaving that batch unreported.
4. **Express One Zone `--batch-size` override warning is silently dropped in the CLI (`src/config/args/mod.rs:749-758`, `src/bin/s3rm/main.rs:38-44`)**: `Config::try_from` logs `tracing::warn!` when overriding an explicit `--batch-size` to `1` for `--x-s3` buckets, but `main()` parses config before initializing tracing (`start_tracing_if_necessary`), so the warning is discarded (verified empirically at `-vvv`).
5. **`--aws-config-file` and `--aws-shared-credentials-file` are ignored without `--target-profile` (`src/storage/s3/client_builder.rs:49-125`)**: Custom config/credentials file paths are only passed to the SDK inside the `S3Credentials::Profile` branch, not in `S3Credentials::FromEnvironment`.
6. **Top-level Lua code runs without timeout before confirmation (`src/lua/engine.rs:92-97`, `src/config/args/mod.rs:803-841`)**: Lua scripts are loaded and executed at top level during `Config::try_from` (before confirmation prompts and during `--dry-run`) without `--lua-callback-timeout` installed. An infinite loop at top level hangs startup indefinitely; during callbacks, the instruction hook also cannot interrupt a blocking native call.

**Selection, filtering, and operator-risk behaviors**

7. **Asymmetry between empty metadata and empty tags (`src/deleter/mod.rs:486-491` vs `557-558`)**: Objects with no user metadata yield `None` (rejected by include filters, passed by exclude filters), whereas objects with no tags yield `Some("")` (empty string) rather than `None`. An untagged object therefore matches patterns such as `--filter-include-tag-regex '.*'` or a negative lookahead without a positive clause (and is deleted), and matches `--filter-exclude-tag-regex '^$'` (and is kept).
8. **Percent-encoding in metadata and tag regex filters (`src/deleter/mod.rs:891-924`)**: Metadata values and tag keys/values are URL-encoded (`urlencoding::encode`) before regex evaluation. CLI `--help` does not state this. An exclude pattern written with unencoded characters (such as spaces or `/`) will not match and will allow deletion.
9. **Unprefixed environment variables (`src/config/args/mod.rs`)**: Almost every CLI option — including safety-critical flags (`FORCE`, `DRY_RUN`, `DELETE_ALL_VERSIONS`, `MAX_DELETE`, `FILTER_*`) — reads from an unprefixed environment variable.
10. **Prefix and regex matching rules**: Prefixes are literal string prefixes (`s3://bucket/logs` matches `logs-old/`), key regexes are unanchored, and the confirmation prompt displays only the target URI — not active filters or `--delete-all-versions`.
11. **Trust in storage responses and live mutations**: Between `--dry-run` and a live run (or between listing and deletion), objects can be added or overwritten; `--if-match` detects modifications only within the same run, is opt-in, cannot be combined with `--delete-all-versions`, and omits the condition if a listing entry has no ETag. Keys returned by listing are not re-checked client-side against the requested prefix, and non-AWS S3-compatible services are untested.

**Limits, cancellation, retries, and concurrency**

12. **`--max-delete` can under-delete and has mismatched failure counts (`src/deleter/mod.rs:382-416`)**: Admission increments a shared `AtomicU64` before buffering, so total deletions never exceed `max_delete`. However, when the threshold is crossed, only the worker that crossed it flushes its buffer; sibling workers drop their already-admitted buffers. With `worker_size > 1` and `batch_size > 1`, anywhere from `0` to `max_delete` objects may be deleted. The object that triggers the limit emits `DeleteError` and `DELETE_FAILED` and sets exit code 3, but does not increment `DeletionStatsReport::stats_failed_objects`.
13. **In-flight deletion uncertainty**: Requests already sent to S3 cannot be recalled on Ctrl+C or `--max-delete`; requests still in flight 3 seconds after cancellation are abandoned with `has_warning` set (S3 may still complete them). A whole-batch `DeleteObjects` transport error exits 1 with individual outcomes in that batch unknown. A second Ctrl+C is ignored during shutdown.
14. **Single-object mode error behavior (`src/deleter/single.rs:68-92`)**: With `--batch-size 1` (the CLI default for Express One Zone), every `DeleteObject` failure — including auth or network failures — is recorded as a per-object warning (`Ok(result)`) rather than stopping the run, and `--force-retry-count` is unused.
15. **Parallel listing concurrency (`src/storage/s3/mod.rs:745-786`)**: A parent listing task drops its semaphore permit before spawning sub-prefix tasks and does not re-acquire one for subsequent pages of the same prefix, so active list calls can exceed `--max-parallel-listings`. The pagination loop guard also compares only against the immediately preceding token, not a full history.

**Library API edge cases**

16. **`Config::for_target` bypasses CLI validation (`src/config/mod.rs:135-144`)**: It sets `force = true` and performs no validation: `worker_size = 0` deletes nothing with no error; `rate_limit_objects < batch_size` can panic inside `leaky_bucket::RateLimiter::acquire`; assigning `filter_callback_lua_script` or `event_callback_lua_script` directly on `Config` does not load or register the script (only `Config::try_from(CLIArgs)` does). Additionally, `get_deletion_stats().duration` is always zero, declining confirmation via `run()` sets `has_error() == true`, and `--delete-all-versions` on an unversioned bucket silently degrades to normal deletion unless `--keep-latest-only` or `--filter-delete-marker-only` is set.

**Documentation mismatches found**

17. `README.md` states dry-run forces a minimum verbosity of `info` regardless of `-q`, but `src/config/args/mod.rs:700-709` only boosts default `Warn` to `Info` and honors `-q`/`-qq`.
18. `README.md` states parallel listing is disabled when `--delete-all-versions` is specified, but `list_object_versions` calls `list_dispatch` (`src/storage/s3/mod.rs:168-171,384-422`), which runs parallel listing for versions too.
19. `README.md` and `src/lib.rs:59` state the pipeline "stalls" if the stats channel is neither read nor closed, whereas `src/pipeline.rs:137` creates an `async_channel::unbounded()` channel (which accumulates in memory rather than stalling).
20. The filter-order doc comment in `src/pipeline.rs:802-812` duplicates items 1 and 2, and `src/safety/mod.rs:241` reports `"no TTY"` even when non-interactivity was triggered by `--json-tracing`.

#### 4. What the Test Suite Establishes — and Its Gaps

**Strengths verified in the tests:**

- **Real S3 state checks in E2E tests**: 126 of the 144 E2E tests query S3 after deletion using an independent `aws_sdk_s3::Client` (`TestHelper`), checking remaining keys and (in 18+ versioning tests) exact version IDs. This covers prefix boundaries (`data/` vs `data-archive/`), literal special-character prefixes (`?`, `#`, `%`, `..`), dry-run non-deletion, bucket-policy `AccessDenied` partial failures, `--if-match` concurrent modification race (3 of 10 objects overwritten after listing), delete-marker preservation under attribute filters, suspended-versioning purges, Express One Zone directory buckets, and 5,000-object / 1,000×2-version runs.
- **Unit and process-level coverage of critical invariants**: Unit tests directly verify zero delete API calls in dry-run, malformed `DeleteObjects` response reconciliation (`reconcile`), HTTP-level pagination and parallel listing via an in-memory connector, `SafetyChecker` confirmation logic, closed-pipe handling, and Unix `SIGINT` exit code `130` against a local fake S3 server.

**Test-suite weaknesses and gaps found:**

- **Inflated unit-test count**: 151 of the 1,082 library tests exercise only test-local mock structs rather than production code (`80` in `src/pipeline.rs`, `37` in `src/property_tests/`, `14` in `src/lister.rs`, `12` in `src/filters/mod.rs`, `8` in `src/deleter/tests.rs`), and several additional tests only check struct field round-trips or constants.
- **Defective or non-failing tests**:
  - `test_lister_emits_exactly_storage_objects` (`src/property_tests/filter_properties.rs:106-152`) discards the `Result` from `rt.block_on(...)` with `let _ = ...`, so its `prop_assert_eq!` assertions cannot fail the test.
  - `warn_as_error_true_single_deleter_failure_cancels` (`src/deleter/tests.rs:3405-3452`) sets `config.batch_size = 2`, testing `BatchDeleter` instead of `SingleDeleter`.
  - `object_deleter_single_mode_sdk_error_preserves_error_code_in_event` (`src/deleter/tests.rs:6401-6445`) registers no event callback and asserts neither events nor error codes.
  - `pipeline_safety_check_cancelled` (`src/pipeline.rs:1828-1867`) sets `force = true` and contains no assertions; `test_configuration_precedence` (`src/config/args/tests.rs:878-897`) sets no environment variables.
- **Smoke-only E2E files**: `tests/e2e_retry.rs` (3 tests) injects no faults or timeouts; `tests/e2e_performance.rs` (5 tests) runs `--rate-limit-objects 200` over 50 objects without measuring elapsed time or rate; `tests/e2e_tracing.rs` (7 tests) never initializes tracing or captures log output; and 11 other E2E tests upload objects and run the pipeline without verifying post-run S3 state.
- **Untested scenarios**:
  - Zero tests supply CLI options via environment variables.
  - No test exercises `--max-delete` with `worker_size > 1` and `batch_size > 1` (all E2E `--max-delete` tests use `--batch-size 1` and check only `remaining >= N`).
  - No process-level test verifies exit code `3`, exit code `101`, interactive TTY prompts end-to-end, or Ctrl+C on Windows.
  - No E2E test covers batch-mode `--if-match` mismatch, Object Lock / MFA delete, real throttling / 5xx retries, non-ASCII keys, `version_id = "null"` objects written *after* suspending bucket versioning, non-latest delete markers under `--keep-latest-only`, or S3-compatible non-AWS endpoints.
  - Several shutdown tests in `src/pipeline.rs` depend on wall-clock sleeps against a 200 ms test grace period (3 s in production).
  - CI (`.github/workflows/ci.yml`) runs unit, property, and CLI tests across 7 Linux/Windows/macOS targets, but does not run the E2E suite.

#### 5. Conclusion: Is s3rm Reliable?

For someone who is not a software engineer, the direct answer is: **on Amazon S3, s3rm v1.8.0 is reliable for its core job of deleting the files you select, provided you preview first and follow basic precautions — but it is not foolproof, and you should not rely on the tool alone to protect irreplaceable data.**

Here is what that means in plain terms:

1. **What the evidence supports:** Across a full line-by-line review of the entire codebase, the core deletion logic is conservatively written. When the tool hits missing data, filter errors, or unexpected S3 responses, it skips the file or stops rather than guessing and deleting. It does not rewrite file paths, it cannot send delete commands in `--dry-run` mode, and it reports failures through non-zero exit codes rather than claiming success. The E2E test suite checks what actually remains in real Amazon S3 buckets across 126 scenarios.
2. **What the evidence does *not* guarantee:** Software — whether written by humans or AI — cannot be proven bug-free by code review or tests. Earlier versions of s3rm had real bugs that were caught and fixed in later releases (including v1.7.1 and v1.8.0). This review still found concrete issues: two panic bugs in unusual edge cases (non-ASCII access keys at `-vvv`, incomplete responses from non-AWS endpoints), a build configuration difference on Linux musl static binaries where panics abort immediately instead of shutting down cleanly with exit code 101, subtle filter pitfalls (percent-encoding on metadata/tags and untagged objects matching empty-string tag regexes), `--max-delete` potentially deleting fewer objects than the limit when running in parallel batches, and gaps in automated testing. In addition, the live-AWS tests were not re-run during this review, and non-AWS S3-compatible services are completely untested.
3. **Why your own safeguards still matter:** Deleting from an unversioned S3 bucket is permanent — there is no "undo" button. Even when the software works exactly as designed, it will immediately delete everything matching a typo in a prefix, an overly broad regex, or an accidental `FORCE=true` environment variable. A `--dry-run` preview also only shows what was in the bucket at that moment; files added or changed before the real run are not frozen.

**Practical precautions if you use s3rm:**

- Always run the exact command with `--dry-run` first and inspect the listed keys before running a real deletion.
- Include a trailing `/` on folder prefixes (for example `s3://my-bucket/logs/` instead of `s3://my-bucket/logs`), and verify no unprefixed environment variables like `FORCE` or `DELETE_ALL_VERSIONS` are set in your shell or CI environment.
- Keep S3 Bucket Versioning enabled on important buckets, restrict the IAM credentials used with s3rm to only the bucket and prefix you intend to clean, and avoid `--delete-all-versions` unless permanent removal is intended.
- Treat `--max-delete` as a ceiling ("no more than N"), not an exact count.
- Always check the exit code (only `0` means a clean run) and verify what remains in the bucket after critical operations.
- If you rely on panic-catching shutdown behavior (`exit 101`), note that the Linux glibc, macOS, and Windows release binaries use `panic = "unwind"`, whereas the pre-built Linux musl static binaries use `panic = "abort"`.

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
