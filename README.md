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

**Important: metadata values are percent-encoded before they are compared with the regular expression.** Metadata keys
are not encoded. Write the encoded form in the pattern; see [Percent-encoding in metadata and tag filters](#percent-encoding-in-metadata-and-tag-filters).
For example, to keep objects whose metadata `note` is `do not delete`, use
`--filter-exclude-metadata-regex 'note=do%20not%20delete'`. With `'note=do not delete'`, the pattern does not match and
**the objects are deleted**.

### Tagging filtering

You can filter objects based on tags.
This crate supports lookaround features.

For example, `'^(?!.*&test=true).*stage=first'` can be used to filter objects that do not contain `test=true` and that contain `stage=first` in the tags.
You can create regular expressions that combine multiple logical conditions with lookaround features — reducing the need for Lua scripts to filter objects with complex patterns.

Note: When using this option, additional API calls are required to get the tags of each object.

**Important: tag keys and values are percent-encoded before they are compared with the regular expression.** Write the
encoded form in the pattern; see [Percent-encoding in metadata and tag filters](#percent-encoding-in-metadata-and-tag-filters).
For example, to keep objects tagged `path=a/b`, use `--filter-exclude-tag-regex 'path=a%2Fb'`. With `'path=a/b'`, the
pattern does not match and **the objects are deleted**.

### Safety first

Unlike most S3 deletion tools, s3rm is designed with **safety as a first-class feature**:

- **Dry-run mode** (`-d`/`--dry-run`) — run the full pipeline (listing, filtering) but simulate deletions without making actual S3 API calls. Each object that would be deleted is logged with a `[dry-run]` prefix, and summary statistics are displayed.
- **Confirmation prompt** — before any destructive operation, s3rm displays the target path with colored text and requires the full word "yes" to proceed. Abbreviated responses like "y" are rejected.
- **Max-delete threshold** (`--max-delete N`) — set a hard limit on how many objects can be deleted in a single run. The pipeline cancels gracefully once the threshold is reached.
- **Force flag** (`-f`/`--force`) — skip confirmation prompts for scripted or CI/CD use.
- **Non-TTY detection** — in non-interactive environments (CI/CD pipelines, cron jobs), where the confirmation prompt cannot be shown, s3rm refuses to run (exit code 2) unless `--force` or `--dry-run` is specified.

If you use s3rm for the first time, use the `--dry-run` option to preview the operation.

### Optimistic locking

With `--if-match`, s3rm uses each object's own ETag (obtained during listing) to include the `If-Match` header in deletion requests.
This prevents race conditions — if another process modifies an object after s3rm listed it, the deletion is skipped rather than removing an object that has changed.

This is the same optimistic locking mechanism available in [s3sync](https://github.com/nidor1998/s3sync).

### Robust retry logic

s3rm uses two layers of retry:

1. **AWS SDK retries** — the AWS SDK for Rust automatically retries transient API failures (5xx, throttling) with exponential backoff. Configured via `--aws-max-attempts` and `--initial-backoff-milliseconds`.
2. **Batch partial-failure fallback** — when a `DeleteObjects` batch request partially fails, s3rm classifies each failed key by error code. Keys that failed with a retryable error (`InternalError`, `SlowDown`, `ServiceUnavailable`, `RequestTimeout`) are retried individually using the `DeleteObject` API. Each such key is tried once, plus up to `--force-retry-count` further times (default: 0).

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
- **Configurable everything** — worker count (1 to 65,535), batch size (1 to 1,000), retry attempts, rate limiting, timeouts, parallel listing depth, and more. All options can be set via CLI flags, and most of the connection, performance, logging, retry and timeout options also via environment variables.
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
- **Retryable errors** (`InternalError`, `SlowDown`, `ServiceUnavailable`, `RequestTimeout`) — s3rm falls back to individual `DeleteObject` API calls for these keys: one attempt per key, plus up to `--force-retry-count` further attempts if it fails (default: 0, meaning a single fallback attempt). The interval between fallback attempts is a fixed delay of `--force-retry-interval-milliseconds` (default: 1000ms). Each individual `DeleteObject` call also benefits from the AWS SDK's own retry logic (Layer 1).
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

#### Percent-encoding in metadata and tag filters

The metadata and tag filters do not compare the regular expression with the original text. s3rm first percent-encodes
metadata values, tag keys, and tag values (metadata keys are left as they are), and then joins them into one string:
`key1=value1,key2=value2` for metadata and `key1=value1&key2=value2` for tags. Every character except
`A-Z`, `a-z`, `0-9`, `-`, `_`, `.`, and `~` is encoded, so the pattern must contain the encoded form:

| Character in the value | Write in the pattern |
|---|---|
| space | `%20` |
| `/` | `%2F` |
| `:` | `%3A` |
| `@` | `%40` |
| `+` | `%2B` |
| `=` | `%3D` |
| `,` | `%2C` |
| `&` | `%26` |
| `%` | `%25` |
| non-ASCII characters (tags only) | their UTF-8 bytes, e.g. `é` is `%C3%A9` |

The hexadecimal digits are uppercase, and matching is case-sensitive by default.

If a plain pattern contains the unencoded character, it does not match, and no warning is shown:

- An **exclude** filter then does not protect the object, and **the object is deleted**.
- An **include** filter then does not select the object, and the object is kept.

Two kinds of patterns need extra care:

- **Negative patterns** such as `^(?!.*path=a/b)` have the opposite effect. As an include filter, this pattern
  **deletes** the objects tagged `path=a/b`. Write `^(?!.*path=a%2Fb)`.
- **Digits and the letters `A`-`F`** can match inside the codes. For example, `^name=.*[0-9]` matches the value
  `data ops`, because it is compared as `data%20ops`.

For non-ASCII **metadata**, S3 is documented to return the value in another encoded form (RFC 2047, `=?UTF-8?B?...?=`),
which s3rm then percent-encodes. Do not rely on non-ASCII characters in metadata patterns.

Always check the result with `--dry-run` first. The key and content-type filters are not affected: they compare the
original text.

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

In a non-TTY environment (stdin or stdout is not a terminal), or with `--json-tracing`, the prompt cannot be shown. Without
`--force` or `--dry-run`, s3rm then deletes nothing and exits with code 2.

### Dry-run mode detail

With `--dry-run`, s3rm runs the full pipeline (listing, filtering) but simulates deletions without making actual S3 API calls:

- Each object that would be deleted is logged at info level with a `[dry-run]` prefix
- Summary statistics (object count, total size) are displayed at the end
- The default verbosity level is raised to info, so that deletion previews are visible without `-v`. With `-q`, or if the
  `RUST_LOG` environment variable selects a less verbose level (e.g. `RUST_LOG=error`), the previews are **not** shown
- No confirmation prompt is shown (since nothing will be deleted)

This is the recommended first step when targeting any new prefix or filter combination.

### Versioning support detail

Without `--delete-all-versions`, deleting from a versioned bucket creates delete markers. The objects appear deleted but previous versions are preserved and can be recovered.

With `--delete-all-versions`, s3rm uses `ListObjectVersions` instead of `ListObjectsV2` to enumerate every version of every object (including delete markers), and permanently deletes them all. Each version counts as a separate object in progress statistics.

With `--keep-latest-only --delete-all-versions`, s3rm lists all versions but only deletes the non-latest ones, keeping the latest version of each object intact. This is useful for enforcing version retention policies. The target bucket must have versioning enabled; otherwise s3rm returns an error.

### Optimistic locking detail

With `--if-match`, s3rm uses each object's ETag (obtained during listing) to include the `If-Match` header in deletion requests.

This serves as optimistic locking — it prevents s3rm from deleting an object that has been modified by another process after s3rm listed it. If the ETag has changed, the deletion is skipped and a warning is logged.

Note: `--if-match` works with both batch deletion (each object's ETag is included in the `DeleteObjects` request) and single-object deletion (`--batch-size 1`, using the `If-Match` header of `DeleteObject`).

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

Parallel listing is also used with `--delete-all-versions`.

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
| `--filter-include-metadata-regex` | Delete only objects whose metadata matches (extra API call; [percent-encoded](#percent-encoding-in-metadata-and-tag-filters)) |
| `--filter-exclude-metadata-regex` | Skip objects whose metadata matches (extra API call; [percent-encoded](#percent-encoding-in-metadata-and-tag-filters)) |
| `--filter-include-tag-regex` | Delete only objects whose tags match (extra API call; [percent-encoded](#percent-encoding-in-metadata-and-tag-filters)) |
| `--filter-exclude-tag-regex` | Skip objects whose tags match (extra API call; [percent-encoded](#percent-encoding-in-metadata-and-tag-filters)) |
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
| `--force-retry-count` | `0` | Additional fallback attempts per key, after the first one, on batch partial failures (batch mode only) |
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

Only the options in the following sections can also be set via environment variables: [Tracing/Logging](#tracinglogging), [AWS Configuration](#aws-configuration), [Performance](#performance), [Retry Options](#retry-options) and [Timeout Options](#timeout-options). The environment variable name matches the long option name in `SCREAMING_SNAKE_CASE` with hyphens converted to underscores (e.g., `--worker-size` becomes `WORKER_SIZE`, `--force-retry-count` becomes `FORCE_RETRY_COUNT`).

In these sections, `--batch-size` and `-v`/`-q` are command-line only. `--aws-config-file` and `--aws-shared-credentials-file` are not read from environment variables by s3rm either; the AWS SDK itself reads `AWS_CONFIG_FILE` and `AWS_SHARED_CREDENTIALS_FILE`.

The other options (e.g., `--delete-all-versions`, `--max-delete`, `--filter-*`) must be specified on the command line, so that a variable set for another purpose cannot change what s3rm deletes. If a variable that was supported in v1.9.0 or earlier but no longer is (e.g., `MAX_DELETE`, `FILTER_EXCLUDE_REGEX`, `DRY_RUN`, `FORCE`, `BATCH_SIZE`, `IF_MATCH`) is set, s3rm exits with an error, whatever its value is and even if the option is also specified, so that it is not silently ignored.

**Precedence:** CLI arguments > environment variables > defaults.

</details>

## CI/CD Integration

s3rm is designed to work seamlessly in automated pipelines.

### Non-interactive mode

In non-TTY environments (CI/CD pipelines, cron jobs), s3rm cannot show the confirmation prompt and refuses to run without `--force` or `--dry-run`. Use `--force` for unattended deletion:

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

s3rm has been tested with Amazon S3. s3rm has comprehensive unit tests, property-based tests (proptest) covering 49 correctness properties, and 144 end-to-end integration tests across 18 test files.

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

### Quality verification (by AI self-assessment, v1.10.0)

| Metric | Value |
|---|---|
| Production code | 9,529 lines of Rust (non-test code in `src/`, 72 source files) |
| Test code | 44,254 lines (4.64x production code) |
| Unit & property tests | 1,183 passing (1,116 lib + 43 binary + 24 CLI integration), 0 failing |
| Property-based tests (proptest) | 58 proptest macros across 21 test files |
| E2E integration tests | 144 tests across 18 test files, all verified against live AWS S3 |
| Total tests | 1,342 passing (1,183 unit/property + 144 E2E + 15 doc-tests), 0 failing |
| Code coverage (llvm-cov) | 98.87% lines, 98.46% functions |
| Static analysis (clippy) | 0 warnings |
| Dependency audit (cargo-deny) | advisories ok, bans ok, licenses ok, sources ok |
| Security review (Claude Code) | No issues found |
| Development | 736 commits, 101 PRs |
| Code reuse from [s3sync](https://github.com/nidor1998/s3sync) | ~90% of architecture |

The codebase was built through spec-driven development: 45 tasks executed sequentially, each as a separate PR with human oversight. Every pull request is reviewed by two AI tools ([GitHub Copilot](https://github.com/features/copilot) and [CodeRabbit](https://www.coderabbit.ai/)) and by a human reviewer before merging. Audit checkpoints verified implementation against specifications at multiple stages. Property-based testing (proptest) exercises correctness properties across randomized inputs, complementing deterministic unit tests and live-AWS end-to-end tests.

**Reliability assessment:** The systematic development process, high test density (about 4.6x test code to production code), zero static analysis warnings, clean dependency audit, 98%+ code coverage, and heavy reuse from a proven sibling project are strong quality indicators. As with any new software, reliability will be further demonstrated through real-world usage over time.

### AI assessment of safety and correctness (by Claude, Anthropic)

<details>
<summary>Click to expand the full AI assessment</summary>

> Assessment date: December 25, 2026
>
> Assessed version: s3rm-rs v1.10.0 (commit `c4a482a`; only `README.md` differs from the `v1.10.0` tag)
>
> Assessor: Claude Opus 5.6 (Anthropic), an AI model. s3rm was also written by AI. This is not an audit by a human or by an independent organization
>
> Scope: all Rust source code, test code, build settings and release workflows in this repository. The source code of third-party libraries was not audited as a whole
>
> How the code was read: the assessor read all non-test code directly. The test code was read in full by seven further AI instances, which reported what the tests assert; the assessor relied on those reports and checked only some of their statements. One more AI instance reviewed the non-test code separately and reported its own findings. Findings marked "reproduced" were reproduced by the assessor
>
> What was run: the unit, command-line and documentation tests, `cargo fmt`, `cargo clippy`, `cargo deny`, and the program itself against a simulated S3 server on the same computer (macOS, Apple silicon). **The assessor did not run anything against real Amazon S3.** The end-to-end (E2E) tests that use real AWS were not run by the assessor. Their coverage is included in `lcov.info`, which was supplied with the repository

**The question:** s3rm deletes data, and the deletion often cannot be undone. Does it delete exactly what it was told to delete, and nothing else?

#### Summary of the answer

- In 144 test runs against the simulated server, the set of deleted objects was exactly the expected set every time.
- No case was found in which the command-line program deleted an object that its listing and filters, as implemented, had not selected.
- Cases were found in which the filters or the connection settings, as implemented, do **not** mean what a user may expect. In some of them, objects the user meant to protect are deleted, or the program works on a different storage service, without a warning. They are listed under "Defects and weaknesses found".
- `--dry-run` sent no delete request in any run. It is the main way to notice most of these cases before data is lost.

#### What protects against operator mistakes

Confirmed by reading the code; items marked (run) were also confirmed by running the program.

- Without `--force`, the program asks for confirmation. Only the exact word `yes` is accepted; spaces around it are ignored. `y`, `YES` and an empty answer deleted nothing (run).
- If no terminal is available to ask on, the program refuses to start and exits with code 2, unless `--force` or `--dry-run` is given (run).
- `--dry-run` goes through listing and filtering but skips the one place in the code that calls the delete function (run).
- `--max-delete N` is an upper limit. More than N objects were never deleted (run). Fewer can be; see item 7 below.
- Environment variables no longer set options that decide what is deleted. If one that was supported earlier is still set, such as `DELETE_ALL_VERSIONS` or `FORCE`, the program exits with code 2 and names it (run). Connection settings, such as the endpoint and the profile, can still come from environment variables.

#### What the code does to delete only what was selected

- **Listing:** if a listing request fails, or S3 returns an incomplete page without saying how to continue, the run ends with an error instead of treating the list as complete.
- **Uncertain values:** if the key pattern, size or time check cannot be evaluated, the object is kept. If reading an object's metadata, content type or tags fails for any reason other than "not found", the run stops.
- **Lua filters:** only the value `true` selects an object. `nil` keeps it, and any other non-boolean value stops the run.
- **Batch results:** S3's answer to a batch deletion is compared with the objects that were requested. Objects missing from the answer are not counted as deleted.
- **Changed objects:** with `--if-match`, S3 is asked to delete an object only if it is unchanged since it was listed. In a run where 50 of 500 objects changed after listing, those 50 were kept and reported as failures. Without `--if-match`, they were deleted.
- **Internal crashes:** a crash in one part of the program is recorded and the run does not report success.

#### Test against a simulated S3 server

The assessor wrote a small server that imitates the S3 operations s3rm uses, and a separate calculation of what each run should delete. The release build of the program was run with 36 scenarios, each with 4 different sets of random data (144 runs, 300 to 1,580 objects or versions per run). Object names included spaces, `%`, `+`, `&`, `<`, quotes, tabs, line breaks, Japanese characters, empty path parts and `../`.

| Area | Scenarios | Runs in which the deleted set was exactly as expected |
|---|---|---|
| Whole bucket: parallel and sequential listing, small pages, single and batch requests | 4 | 16 of 16 |
| Prefixes, including special characters | 9 | 36 of 36 |
| Filters: name, size, time, content type, metadata, tags, Lua, and a combination | 14 | 56 of 56 |
| Versions: default mode, all versions, suspended versioning, `--keep-latest-only`, `--filter-delete-marker-only`, size filter | 6 | 24 of 24 |
| `--if-match` with unchanged objects, `--dry-run`, refusal without a terminal | 3 | 12 of 12 |

Further runs caused failures on purpose:

| Situation | Result |
|---|---|
| S3 refuses 100 of 1,000 objects | 900 deleted, 100 reported as errors, exit code 3 |
| 100 of 1,000 objects fail with a temporary error in a batch | All 1,000 deleted after retrying one by one, exit code 0 |
| 2 of every 3 requests are rejected as too frequent | All 1,000 deleted, exit code 0 |
| Listing is refused partway through 5,000 objects (20 runs) | Exit code 1 every time; some objects had already been deleted every time |
| S3 refuses every batch request | Nothing deleted, exit code 1; the summary shows 0 deleted and 0 errors |
| S3 deletes the objects but answers with an error | Exit code 1; the summary shows 0 deleted although 200 had been deleted |
| Ctrl+C during deletion (2 runs) | Stopped within about 1 second, exit code 130; the number logged as deleted matched the server |

A simulated server is not Amazon S3. These results show how the program behaves when the server behaves as the assessor understands S3 to behave.

#### What the existing tests establish

| Measure | Value |
|---|---|
| Tests run by the assessor | 1,183 passed, 0 failed (1,116 library, 43 program, 24 command-line), plus 15 documentation tests; the full set was run three times with the same result |
| `cargo fmt`, `cargo clippy --all-features`, `cargo deny check` | No errors; no known security advisories reported in dependencies |
| E2E tests against real AWS | 144 exist; not run by the assessor, and not run by the automated checks on GitHub |
| Coverage in `lcov.info` (unit and E2E combined) | 98.87% of lines, 98.46% of functions |
| The same, counting only non-test code (assessor's calculation) | 98.67% of lines (3,926 of 3,979) |

Coverage shows which lines were executed. It does not show that the results were checked. According to the reading of the test code:

- **Strong:** the tests of the deletion component check exact names, versions and ETags, malformed answers from S3, cancellation and dry-run.
- **Weak:** some tests exercise only stand-in objects defined in the tests, not the real code. This applies to 80 of the 138 tests in `pipeline.rs`. One property test (`test_lister_emits_exactly_storage_objects`) discards its result, so its checks on the listed objects cannot fail.
- **E2E:** 82 of the 144 tests list the bucket again and check which objects survived. Five filter tests that also use a prefix would still pass if the filter selected the opposite objects; the versions without a prefix would detect this. The largest test bucket has 5,000 objects.
- **Not covered by the E2E tests:** S3 throttling, Ctrl+C, the confirmation prompt, Object Lock, MFA delete, S3-compatible services other than AWS, and `--if-match` with an object changed during a batch deletion.

#### Defects and weaknesses found

**Can delete objects that the user meant to keep, or act on the wrong storage**

1. **Lua filter ignored when s3rm is used as a Rust library (reproduced).** The library documentation says to set `config.filter_callback_lua_script`. When it is set directly, the script is never loaded, and there is no error. With a filter that keeps everything, all 300 objects were deleted. The command-line option `--filter-callback-lua-script` is not affected.
2. **Metadata and tag filters compare encoded text (reproduced).** A space, `/` and many other characters are converted to codes such as `%20` before the comparison. `--filter-exclude-tag-regex 'path=a/b'` therefore protected nothing: all 50 objects with that tag were deleted without a warning. `path=a%2Fb` protected them. This is documented in this README and in `--help`, but the program does not warn when it happens.
3. **Exclude filters on metadata do not protect objects without metadata (reproduced).** The pattern `^(?!.*retain=false)` is meant to protect everything except objects marked `retain=false`. An object with no metadata was deleted. The same pattern used on tags protected an object with no tags. This difference is not documented.
4. **A wrong profile can silently change the destination (reproduced).** If the custom endpoint is defined in a profile, and `AWS_PROFILE` contains a name that does not exist, the profile is ignored without a message. The same happens when `--aws-config-file` has no `default` profile and none is selected, or when the profile chosen with `--target-profile` exists only in the credentials file. The program then uses its other settings, which by default means Amazon S3. Harm requires that the credentials in use are valid there and that a bucket with the same name exists. When custom files are given, a missing file, or an `AWS_PROFILE` missing from the custom config file, does produce an error.
5. **`--if-match` is not applied when the server gives no ETag (reproduced).** The object is deleted without the check and without a warning. Amazon S3 normally returns ETags; this concerns other services.

**The information shown is incomplete or misleading**

6. **Confirmation prompt (reproduced).** It shows the bucket and prefix, but not the endpoint, the profile, the filters or `--delete-all-versions`. It says that objects cannot be recovered "if versioning is not enabled". With `--delete-all-versions`, objects cannot be recovered even if versioning is enabled.
7. **`--max-delete N` can stop early (reproduced).** With a limit of 100, 19 of 40 runs deleted fewer than 100, and the lowest was 11. Exit code 3 was returned every time. Dry-run does not predict the number. The error count also includes objects that were never attempted.
8. **Dry-run is not always labelled (reproduced).** The last line on a terminal says "deleted 30 objects" without "dry-run". With `--quiet` it is the only line shown. With `--quiet` or `RUST_LOG=error`, the list of objects is not shown; this part is documented.
9. **Totals can be too low after a failed request (reproduced).** See the two rows with 0 deleted in the table above. The exit code still reports failure.
10. **Name filter that cannot be evaluated (reproduced).** The object is kept and a warning is logged, but the exit code is 0, even with `--warn-as-error`.

**Robustness**

11. **Different exit code in the Linux musl downloads.** They are built with a setting that ends the process immediately on an internal crash. A build with the same setting on macOS ended with signal 6 (shown by shells as 134), not the documented 101 (reproduced on macOS; the musl files themselves were not tested).
12. **Internal crashes on unusual input (reproduced).** A listing entry without a size causes a crash (exit code 101), as can an access key with non-ASCII characters combined with `-vvv`. Amazon S3 always sends the size; other services might not. In the first case, the one object listed had already been deleted.
13. **Lua limits can be bypassed (reproduced).** A script that catches errors with `pcall` can ignore the time limit. In the default mode, `dofile` can still run other Lua files on the computer, although a comment in the source code says file access is prevented. Run only scripts you trust.
14. **Library: `worker_size = 0` or an already cancelled run deletes nothing and reports no error (reproduced).** The command line does not accept 0 workers.

#### Behavior by design that can surprise

- A prefix is text, not a folder. `s3://bucket/logs` also matches `logs-old/file`. Write `logs/` to mean the folder.
- `--delete-all-versions` removes versions permanently. If versioning was never enabled on the bucket, the program performs a normal deletion without a message, which is also permanent.
- With `--keep-latest-only`, if the latest entry is a delete marker (the object was already deleted), all versions holding data are removed and only the marker is kept.
- Removing a delete marker makes the older object visible again. Permanently deleting the newest version makes the previous version the current one.
- In size filters, a lowercase `b` means bits: `100mb` is 12.5 million bytes, not 100 million. This is documented.
- Objects are deleted while listing continues. If the run fails or is interrupted, what was already deleted stays deleted.
- An object overwritten after it was listed is still deleted, unless `--if-match` is used.
- Declining the prompt gives exit code 0, so a script cannot distinguish it from a completed run by the exit code.

#### Conclusion: can s3rm be relied on?

**For people who are not software engineers:** s3rm is like a machine that destroys documents according to written instructions. In every comparison made here, it destroyed exactly the documents the instructions selected. When it failed, it normally said so. The main danger found is different: in a few situations, the instructions do not mean what the person writing them thinks, and the machine does not say so. Destroyed documents often cannot be brought back.

**For the command-line program, the answer is: yes, for ordinary use and with precautions; not without them.**

- **Deleting everything under a prefix, or selecting by name, size or time:** no wrong deletion was found. It can be relied on if the dry-run result is checked first.
- **Protecting objects with metadata or tag filters:** do not rely on the filter alone. Check in a dry-run that the objects to be protected are absent from the list (items 2 and 3).
- **Storage services other than Amazon S3:** give the address with `--target-endpoint-url` instead of relying on a profile, and test with unimportant data first (items 4, 5 and 12).
- **Using s3rm as a Rust library with a Lua filter:** do not set the script path directly on `Config` in this version (item 1).
- **Data that cannot be replaced:** do not rely on s3rm, or on any deletion tool, as the only protection. Keep a separate backup.

Before each important deletion:

1. Run the same command with `--dry-run`, without `--quiet`, and read the list.
2. Check the bucket, the prefix and the storage service. The prompt does not show the storage service.
3. Set `--max-delete` to a number slightly above what you expect. Consider `--if-match` if others may be changing the data.
4. Afterwards, check the exit code. If it is not 0, list the bucket to see what remains; do not rely only on the totals shown.

**What this assessment cannot show:** it does not prove that there are no other defects. The assessor did not test real Amazon S3, buckets with millions of objects, Windows or Linux. Both the program and this assessment were made by AI, and AI can overlook errors. How the program behaves in long-term use by many people was not examined.

**Rating: 7 / 10**

| | Reasons |
|---|---|
| For | The deleted set matched exactly in all 144 comparison runs. Dry-run never deleted. In most uncertain cases, objects are kept or the run stops. Failures of S3 were reported through the exit code. All tests that were run passed |
| Against | Filters on metadata and tags, and a wrong profile name, can lead to unintended deletion without a warning. The documented way to set a Lua filter in the library has no effect. The prompt omits important facts and can mislead about recovery. Some tests check little. The assessor did not verify behavior on real S3 |

The rating is the assessor's judgment, not a measurement. It applies to the command-line program used with the precautions above. It does not apply to use as a library with a Lua script set directly on `Config`.

</details>

### AI assessment of safety and correctness (by Codex)

<details>
<summary>Click to expand the full AI assessment</summary>

**s3rm-rs 1.10.0 · revision `8c93f64a` · December 25, 2026**

**A file you never saw in the preview can be deleted.** In a local simulation, `--dry-run` showed only `logs/a`. I then changed the ETag of `logs/a` and added `logs/b` to the listing. Even with `--if-match` enabled in both runs, s3rm requested deletion of both files. It read the list again and used the new ETags.

#### What the safeguards cover

- **Location.** By default, the interactive CLI shows the target and asks for `yes` before listing files. It warns when the entire bucket is in scope. An [S3 prefix](https://docs.aws.amazon.com/AmazonS3/latest/userguide/using-prefixes.html) matches the beginning of a name. For example, `logs` also matches `logs-backup/file`. Use `logs/` to exclude that name.
- **Changes during a run.** By default, s3rm deletes by name. With `--if-match`, it includes the ETag from that run’s listing when available. [Amazon S3 rejects the delete if the current ETag differs](https://docs.aws.amazon.com/AmazonS3/latest/userguide/conditional-deletes.html). This check does not reapply tag, age or other filters at deletion time.
- **Tag exclusions.** The [tag filter](src/deleter/mod.rs#L908) encodes spaces as `%20`. In a local test with the tag `policy=do not delete`, the exclusion pattern `policy=do not delete` allowed deletion. The pattern `policy=do%20not%20delete` prevented it.
- **Number of deletions.** The [shared counter](src/deleter/mod.rs#L382) counts entries after filtering, before deletion succeeds or fails. Two versions of one file count twice. By the time s3rm detects more matches than `--max-delete` allows, some deletions may already have succeeded.
- **Version history.** On a bucket with versioning enabled, an [ordinary delete hides the file, while deletion by version ID permanently removes that version](https://docs.aws.amazon.com/AmazonS3/latest/userguide/DeletingObjectVersions.html). With `--delete-all-versions --keep-latest-only`, s3rm keeps the entry marked latest, even when it is a delete marker. In that case every older copy can be lost. Conversely, [removing a current delete marker can expose an older copy](https://docs.aws.amazon.com/AmazonS3/latest/userguide/ManagingDelMarkers.html).

#### What the client sent

I ran the CLI and a Rust program against a local server with dummy credentials and one deletion worker. The server recorded requests and returned scripted replies. The last three rows use deliberately faulty listings to check how the client handles them. They do not establish that Amazon S3 returns such listings.

| Safeguard checked | Observed result | Met? |
|---|---|---|
| Refuse unattended deletion without `--force` | The CLI exited with code 2 before contacting the server. | Yes |
| Send no deletes during a preview | The server received one listing request. The preview counted one simulated deletion. | Yes |
| Limit three matches to two with `--max-delete 2` | The batch contained two names. The CLI exited with code 3. | Yes |
| Distinguish individual results in a mixed batch | Of four entries, one succeeded, one returned `SlowDown`, one returned `AccessDenied` and one had no result. Only the throttled entry was retried, with its original ETag. The CLI reported two successes and two errors and exited with code 3. | Yes |
| Preserve the latest delete marker | With `--keep-latest-only`, the request named both older version IDs and omitted the latest marker. | Yes |
| Honor a Lua filter that always returns `false` through the CLI | The CLI skipped the file and sent no delete. | Yes |
| Honor the same script when its path is assigned directly to the Rust configuration | The library reported no registered filter, sent a delete and reported success. | No |
| Reject a name outside the requested prefix | The server returned `other/b` for `logs/`. The [listing code](src/storage/s3/mod.rs#L648) passed it through and the client requested its deletion. | No |
| Require an ETag when `--if-match` is set | With the ETag missing, the client sent both [single](src/deleter/single.rs#L42) and [batch](src/deleter/batch.rs#L639) requests without a condition. | No |
| Require a version ID when deleting an older version | With the ID missing and `--keep-latest-only` enabled, the client sent a delete by name alone. | No |

**Rust library users.** [`Config::for_target`](src/config/mod.rs#L135) sets `force = true` and leaves `dry_run = false`. Assigning `filter_callback_lua_script` stores the path, but the [pipeline](src/pipeline.rs#L890) checks for a registered callback. In a second Rust test, passing the script to [`build_config_from_args`](src/config/args/mod.rs#L613) via `--filter-callback-lua-script` registered the filter and prevented deletion. Check `config.filter_manager.is_callback_registered()` before relying on a callback.

#### How to interpret a result

**Exit code 0 does not prove that every intended file was deleted.** Declining the prompt returns 0. In another local test, a Lua event script missing `on_event` produced warnings, a delete request and exit code 0 even with `--warn-as-error`. That option promotes warnings recorded by the [pipeline](src/pipeline.rs#L575). Some warnings appear only in the log.

Listing, filtering and deletion overlap. An error or Ctrl+C can leave earlier deletions in place, and requests already sent may finish after cancellation. The client does not list the bucket again to verify the final contents. Check the remaining files and versions independently, especially after an interruption or partial failure.

#### Review scope and test evidence

I reviewed the branch’s 97 Rust files and two Lua examples, including the build script, CLI, library and tests. I also checked the build and release configuration. The review excluded third-party dependency source and published binaries.

- On macOS ARM64, `cargo test --all-features --locked --offline` passed **1,198 tests** across the library (1,116), binary (43), CLI integration tests (24) and documentation (15).
- With `--no-default-features`, **1,142 passed and one failed**. [The failing test](src/property_tests/cross_platform_properties.rs#L336) expects the parser to accept a Lua option when Lua support is disabled. I confirmed that the CLI rejects the option.
- Clippy passed on all targets with `e2e_test` enabled. The 18 end-to-end (E2E) files define 144 tests. I did not rerun them against AWS. They include [a check that all 20 files remain after a preview](tests/e2e_safety.rs) and [a check that three files replaced during a run survive conditional deletion](tests/e2e_optimistic.rs).

The supplied `lcov.info` combines unit and E2E coverage across 65 files under `src/`, including test code. Its summary fields and individual records give different totals.

| Counting method | Lines hit / counted | Functions hit / counted |
|---|---:|---:|
| Sum of file summaries (`LH/LF`, `FNH/FNF`) | 17,254 / 17,451 (98.87%) | 1,912 / 1,942 (98.46%) |
| Individual records with positive counts (`DA`, `FNDA`) | 16,231 / 16,377 (99.11%) | 2,670 / 2,942 (90.75%) |

Excluding test-only files and `#[cfg(test)]` items from the individual line records leaves **3,889 of 3,942 lines hit (98.66%)**. The report supplies no separate rates for the two suites, branch coverage or test pass counts. Execution alone cannot establish that a safeguard works. For example, [a passing test](src/deleter/tests.rs#L6581) explicitly expects a batch delete without an ETag when the listing omits it.

#### Conclusion: can s3rm be relied on?

**Yes, for routine cleanup of replaceable files in a location you control. I would not rely on it alone to protect the only copy of important data.** Restrict deletion permissions to the intended location, pause changes while previewing and deleting, and keep a recoverable copy outside those permissions. If you must delete exactly the files you approved in a preview, s3rm cannot guarantee that.

**Safety and correctness rating — 6/10.** I gave one point for each safeguard met in the table. The four missed checks concern direct Rust filter configuration and three faulty server replies. The choice and equal weighting of these checks are my judgment. The score does not measure the likelihood of data loss.

</details>

### AI assessment of safety and correctness (by Gemini)

<details>
<summary>Click to expand the full AI assessment</summary>

> Assessment date: December 25, 2026
>
> Assessor: Gemini (Google DeepMind). s3rm was generated by AI, and this assessment was also performed by AI; it is not a formal proof, human audit, or certification.
>
> Assessed version: s3rm-rs v1.10.0 (tag `v1.10.0`, commit `2a97fd9`; branch `main` HEAD `fadb8a5`, which differs from `2a97fd9` only in `README.md`, with no changes to Rust source, tests, or build files).
>
> Scope: Complete, unsampled line-by-line review of all 97 Rust source files (53,908 lines across `src/`, `tests/`, `examples/library_usage.rs`, and `build.rs`), both Lua example scripts (156 lines), `Cargo.toml`, `deny.toml`, `Dockerfile`, `CHANGELOG.md`, `SECURITY.md`, `tests/README.md`, and all 5 files in `.github/workflows/`. Third-party crate source code was not audited.
>
> Method: Every production source file, unit test file, property test file, CLI integration test file, E2E test file, example, manifest, and workflow in the repository was read directly line-by-line by the assessor. All counts, command results, and reproduced behaviors reported below were collected directly from this checkout.
>
> Local execution: `cargo fmt --check`, `cargo clippy --all-targets --all-features -- -D warnings` (both standard and with `RUSTFLAGS="--cfg e2e_test"`), `cargo test --all-features --locked`, `cargo test --doc --all-features --locked`, `cargo test --no-default-features --locked`, `cargo deny check` (offline advisories, bans, licenses, sources), and targeted runs of the compiled `s3rm` binary against a local HTTP S3 simulator were executed on macOS. The 144 live-AWS E2E tests (`#[cfg(e2e_test)]`) were compiled and linted but **not executed** against AWS. Coverage data was parsed directly from `lcov.info` (timestamped December 25, 2026); `lcov.report` was not present in the repository.

#### 1. Quantitative Verification and Coverage

| Check | Observed result (v1.10.0 / HEAD `fadb8a5`) |
|---|---|
| Source size (`src/`, 72 Rust files) | 40,835 lines total (11,986 production lines + 28,849 test lines, excluding test-only files and `#[cfg(test)] mod tests` blocks) |
| Integration & E2E tests (`tests/`, 23 Rust files) | 12,948 lines total |
| Examples & build script (`examples/library_usage.rs`, `build.rs`) | 125 lines of Rust (+ 156 lines in `examples/*.lua`) |
| Unsafe blocks in production code (`src/`) | 1 (`Lua::unsafe_new()` in `src/lua/engine.rs:76`, reachable only with `--allow-lua-unsafe-vm`) |
| Library unit & property tests (`cargo test --all-features --locked`) | 1,116 passed, 0 failed (requires `SSL_CERT_FILE` / native root cert store access on macOS) |
| Binary unit tests (`cargo test --all-features --locked`) | 43 passed, 0 failed |
| CLI subprocess tests (`cli_broken_pipe`: 4, `cli_exit_codes`: 14, `cli_sigint_exit_code`: 6) | 24 passed, 0 failed (`cli_sigint_exit_code` requires local loopback TCP binding) |
| Doc-tests (`cargo test --doc --all-features --locked`) | 15 passed, 0 failed |
| Total local `--all-features` tests executed | 1,198 passed, 0 failed |
| `--no-default-features` tests (`cargo test --no-default-features --locked`) | Library: 1,060 passed, **1 failed** (`test_lua_script_path_existing_file_accepted` in `src/property_tests/cross_platform_properties.rs:337-356`, missing `#[cfg(feature = "lua_support")]`); binary: 43 passed; `cli_broken_pipe` + `cli_exit_codes`: 18 passed; doc-tests: 15 passed |
| Property-based test blocks (`proptest!`) | 58 macros across 21 files |
| Live-AWS E2E tests (`tests/e2e_*.rs`, 18 files) | 144 `#[tokio::test]` functions; compiled & clippy-checked under `--cfg e2e_test`, not executed against AWS |
| `cargo fmt --check` | Clean (0 diffs) |
| `cargo clippy --all-targets --all-features -- -D warnings` (with & without `--cfg e2e_test`) | 0 warnings |
| `cargo deny check` (`advisories` offline, `bans`, `licenses`, `sources`) | All 4 checks `ok` (13 warnings from duplicate transitive crates and unused license allowance; 0 advisories, 0 yanked crates) |

**Coverage analysis (`lcov.info`, timestamped December 25, 2026, 65 instrumented `src/` files combining unit and E2E runs; 7 of 72 `src/` files are module re-exports, trait-only definitions, or `include!`/test modules omitted from instrumentation; `lcov.report` was absent):**

| Metric | Hit / Total | Rate | Notes |
|---|---:|---:|---|
| Per-file summary lines (`LH/LF`) | 17,254 / 17,451 | 98.87% | Includes test code inside `src/` |
| Per-file summary functions (`FNH/FNF`) | 1,912 / 1,942 | 98.46% | Includes test code inside `src/` |
| Individual line records (`DA`, deduplicated by line) | 16,231 / 16,377 | 99.11% | Differs from `LH/LF` due to `llvm-cov` multi-instantiation accounting |
| Individual function records (`FNDA`) | 2,670 / 2,942 | 90.75% | Includes monomorphized / async state-machine instantiations |
| Production code only (unique `DA` lines excluding test-only files and `#[cfg(test)] mod tests` blocks) | 5,482 / 5,535 | 99.04% | 53 uncovered production lines across 13 files |
| Branch coverage (`BRH/BRF`) | 0 / 0 | Not recorded | `lcov.info` contains no branch records |

Line numbers in `lcov.info` align with HEAD (`parse_from_args` is at line 602 in both `lcov.info` and `src/config/args/mod.rs`). The 53 uncovered production lines are concentrated in process-exit and rare error paths: `src/bin/s3rm/main.rs` (16 lines: confirmation-declined exit `0`, completion-script write error, indicator panic, `has_panic()` exit `101`, `EXIT_CODE_WARNING` exit `3`, empty-error fallback, and `S3rmError::Cancelled` loop return), `src/pipeline.rs` (14 lines: terminator/supervisor panic handlers, cooperative worker stop branch, `is_cancelled_error` branch, completion-event timeout log, and unreachable guard), `src/bin/s3rm/tracing_init.rs` (5 lines: `PipeSafeWriter::flush`), `src/lua/filter.rs` (4 lines: `set_global_hook` failure), `src/callback/user_defined_event_callback.rs` and `user_defined_filter_callback.rs` (4 lines total, disabled by default), `src/deleter/mod.rs` (3 lines: non-closed channel receive error and whole-batch error branch), `src/deleter/batch.rs` (2 lines: post-sleep cancellation check), and 1 line each in `src/bin/s3rm/ctrl_c_handler/mod.rs`, `src/bin/s3rm/indicator.rs`, `src/stage.rs`, `src/storage/s3/mod.rs`, and `src/types/mod.rs`. None of these 53 lines sits inside a filter predicate, dry-run gate, confirmation check, `--max-delete` admission check, or batch-response reconciliation.

Line coverage proves only that a line ran in some test; `lcov.info` does not separate unit from E2E execution, records no branch/condition combinations, and does not prove the absence of logic defects.

#### 2. Verified Safety and Correctness Mechanisms

Direct inspection of all 11,986 production lines in `src/`, combined with local tests on the compiled v1.10.0 binary, confirmed the following safeguards against a conformant Amazon S3 endpoint:

- **v1.10.0 environment-variable removal and fail-fast rejection (`src/config/args/removed_env.rs:10-70`, `src/config/args/mod.rs:764`). Reproduced.** All 30 environment variables that previously controlled destructive scope, filters, confirmation, dry-run, batch size, `--if-match`, `--warn-as-error`, or Lua callbacks (`DRY_RUN`, `FORCE`, `BATCH_SIZE`, `IF_MATCH`, `DELETE_ALL_VERSIONS`, `MAX_DELETE`, `KEEP_LATEST_ONLY`, `FILTER_*`, `WARN_AS_ERROR`, `ALLOW_LUA_UNSAFE_VM`, etc.; 24 without `lua_support`) are no longer read and now abort with exit code `2` regardless of value (including `false` or empty string), except under `--auto-complete-shell`. Only 28 connection, performance, tracing, retry, and timeout environment variables remain active.
- **v1.10.0 custom AWS config/credentials file handling and pre-prompt validation (`src/storage/s3/client_builder.rs:101-206`, `src/pipeline.rs:300`). Reproduced.** `--aws-config-file` and `--aws-shared-credentials-file` are now wired into SDK configuration across all credential modes (`FromEnvironment`, `Credentials`, and `Profile`), not only when `--target-profile` is set. `check_profile_files()` runs before confirmation and exits with code `2` (`S3rmError::InvalidConfig`) if a custom file cannot be read, if `--target-profile` or `AWS_PROFILE` is undefined in the loaded files, or if `AWS_PROFILE` is missing from `--aws-config-file`.
- **Target parsing and verbatim key/prefix handling (`src/config/args/mod.rs`, `src/types/mod.rs`, `src/storage/s3/mod.rs`, `src/deleter/`).** The target prefix is passed verbatim to `ListObjectsV2` / `ListObjectVersions`, and keys returned by S3 are passed verbatim to `HeadObject`, `GetObjectTagging`, `DeleteObject`, and `DeleteObjects` without path normalization, stripping, or URL-decoding. Bucket names containing `?` or `#` are rejected (`src/config/args/mod.rs:92-95`, `src/types/mod.rs:462-466`).
- **Pre-deletion confirmation and non-TTY guard (`src/safety/mod.rs:226-291`).** Without `--force` or `--dry-run`, non-TTY stdin/stdout or `--json-tracing` aborts with exit code `2` before any S3 API request. Interactive runs require exact trimmed lowercase `"yes"` (`src/safety/mod.rs:286`); any other input or EOF exits `0` with no API calls. Whole-bucket targets display an escalated warning.
- **Dry-run isolation (`src/deleter/mod.rs:661-686`).** All three S3 deletion API call sites (`src/deleter/single.rs:57`, `src/deleter/batch.rs:187`, `src/deleter/batch.rs:663`) are unreachable when `dry_run == true`. Listing, versioning detection, `HeadObject`, `GetObjectTagging`, and filter/event callbacks still run, so `--dry-run` exercises the same selection logic as live deletion. `--dry-run` and `--force` conflict on the CLI.
- **Fail-closed filtering and delete-marker protection (`src/filters/`, `src/deleter/mod.rs`, `src/lua/filter.rs`).** Missing filter config values, negative object sizes, timestamp conversion failures, key-regex runtime errors, and missing `is_latest` fields all evaluate to `false` (keep). Size, content-type, metadata, and tag filters explicitly skip `DeleteMarker` entries (`src/filters/larger_size.rs:46`, `smaller_size.rs:46`, `src/deleter/mod.rs:442,539`), preventing HTTP 405 failures and accidental object resurrection. Lua `filter()` accepts only a boolean or `nil` (keep); any other return type aborts the pipeline with exit code `1` (`src/lua/filter.rs:133-142`). HTTP 404 responses on `HeadObject` and `GetObjectTagging` are skipped cleanly without aborting the run.
- **Batch-response reconciliation and cancellation-safe fallback (`src/deleter/batch.rs:148-247,453-618`).** `reconcile()` groups requested objects and response entries by exact key, matches exact version IDs, ignores unrequested keys, marks mixed-code keyless errors as `Ambiguous` (no retry), and marks omitted or contradictory entries as `NotReported` (no retry). Cancellation is checked before each fallback attempt and during retry sleep, with a 1-second cap on waiting for an in-flight fallback.
- **Listing loop guards and versioning detection (`src/storage/s3/mod.rs:459-508,788-835,871-876`).** Truncated responses missing a continuation token / key marker, or repeating the previous token / marker pair, fail with an error rather than looping. Sub-prefix errors or panics in parallel listing cancel the pipeline and propagate an error. Both `Enabled` and `Suspended` buckets are treated as versioned.
- **Stage supervision and exit-code reporting (`src/pipeline.rs`, `src/bin/s3rm/main.rs`).** Every pipeline stage is supervised and awaited before `run()` returns. `ReportingActivity` (`src/deleter/mod.rs:132-272`) lets delete workers finish reporting already-executed deletions after cancellation unless stalled for 3 seconds; any aborted stage sets `has_warning` (exit `3`, or `1` with `--warn-as-error`). No code path was found where a listing failure, stage error, or deletion failure exits `0`.
- **Credential handling (`src/types/mod.rs:568-589`, `src/config/args/mod.rs:391-401`).** `AccessKeys` derives `Zeroize`/`ZeroizeOnDrop` and redacts secrets in `Debug`; credential CLI flags set `hide_env_values = true`.

#### 3. Defects, Edge Cases, and Operational Risks Found

Every item marked **Reproduced** below was observed directly by running the compiled v1.10.0 `s3rm` binary against a local HTTP S3 simulator or local CLI flags.

**Defects that can delete more than intended**

1. **Metadata and tag regex filters match percent-encoded text, and untagged objects evaluate as `Some("")` instead of `None` (`src/deleter/mod.rs:489-490,557,891-924`). Reproduced.**
   - `format_metadata` percent-encodes metadata values, and `format_tags` percent-encodes both tag keys and values, before regex matching. While README and `--help` document this encoding, there is no runtime warning when a pattern contains spaces or literal characters that cannot match encoded output.
   - Running `--filter-exclude-tag-regex 'note=do not delete'` deleted an object tagged `note=do not delete` (exit `0`), and `--filter-exclude-metadata-regex 'note=do not delete'` deleted an object with metadata `note=do not delete` (exit `0`), because spaces were encoded as `%20`.
   - Asymmetry between metadata and tags: objects with empty metadata become `None` (`.filter(|m| !m.is_empty())` at `src/deleter/mod.rs:489`) and are skipped by `--filter-include-metadata-regex '.*'`, whereas untagged objects become `Some("")` (`src/deleter/mod.rs:557`) and are **matched and deleted** by `--filter-include-tag-regex '.*'` or `--filter-include-tag-regex '^(?!.*keep=true)'` (both reproduced, exit `0`).
2. **Rust library API: `config.filter_callback_lua_script` and `config.event_callback_lua_script` are silently ignored (`src/lib.rs:99-100`, `src/pipeline.rs:890`).** The crate documentation shows setting `config.filter_callback_lua_script = Some(...)` on `Config`, but `DeletionPipeline` never reads either field — only `Config::try_from(CLIArgs)` (`src/config/args/mod.rs:795-863`) compiles and registers Lua callbacks. A Rust caller setting `filter_callback_lua_script` directly on `Config` runs with **no filter** and deletes all listed objects without error.
3. **Unconditional delete when ETag is absent under `--if-match`, versionless delete when `version_id` is absent under `--delete-all-versions`, and no client-side prefix check (`src/deleter/single.rs:41-45`, `src/deleter/batch.rs:635-652`, `src/storage/s3/mod.rs:581-649`). Reproduced.**
   - With `--if-match`, an object whose listing omits `<ETag>` is deleted unconditionally in both single (`If-Match` omitted) and batch (`<ETag>` omitted) modes with no warning (exit `0`).
   - With `--delete-all-versions`, a version entry whose listing omits `<VersionId>` issues a versionless `DeleteObject` (exit `0`), creating a delete marker rather than deleting the version.
   - Keys returned by listing are not verified against `self.prefix`: when the simulator returned `other-prefix/secret.txt` for target `s3://test-bucket/p/`, s3rm deleted `other-prefix/secret.txt` (exit `0`). This matches the documented trust assumption for honest Amazon S3, but provides no client-side barrier against buggy S3-compatible servers.

**Panics, build-profile defects, and feature-flag test failure**

4. **Linux musl release binaries disable supervisor panic catching (`Cargo.toml:124-128`, `.github/workflows/cd.yml:100,194`).** Both `linux-musl-x86_64` and `linux-musl-aarch64` release artifacts build with `--profile release-min-size`, which sets `panic = "abort"`. Any panic in a Tokio task aborts the process immediately via `SIGABRT` instead of unwinding into `DeletionPipeline`'s supervisors, bypassing `has_panic`, exit code `101`, sibling cancellation, `PIPELINE_ERROR` events, and final summary output. (Linux glibc, macOS, and Windows releases use `[profile.release]` with `panic = "unwind"`.)
5. **`cargo test --no-default-features` fails (`src/property_tests/cross_platform_properties.rs:304-356`, `.github/workflows/ci.yml:57`). Reproduced.** `test_lua_script_path_existing_file_accepted` is not gated with `#[cfg(feature = "lua_support")]` and fails when `lua_support` is disabled (`--filter-callback-lua-script` is rejected as an unknown flag). The sibling test `test_lua_script_path_nonexistent_rejected` passes for the wrong reason (unknown flag rather than nonexistent file). CI runs `cargo build --no-default-features`, not `cargo test --no-default-features`.
6. **Panic on non-ASCII access keys at `-vvv` (`src/types/mod.rs:592-605`). Reproduced.** `mask_access_key` slices UTF-8 strings by byte index (`&key[..4]`, `&key[key.len() - 4..]`). Running with a multi-byte UTF-8 `--target-access-key` and `-vvv` panicked at `src/types/mod.rs:601` (exit `101`) before any network request. Standard AWS access keys are ASCII and do not trigger this.
7. **Incomplete or malformed listing entries can panic or overflow byte counters (`src/types/mod.rs:106-135`, `src/deleter/mod.rs:647,815`, `src/bin/s3rm/indicator.rs:72`).** `S3Object::{key, size, last_modified}` call `.expect(...)`; when an endpoint omits `<Size>` and no size filter is active, deletion occurs before `size()` panics during result tallying. Negative sizes are rejected by size filters, but without a size filter `size() as u64` wraps near `u64::MAX` and overflows byte totals.

**Reporting, exit-code, AWS config, concurrency, and Lua edge cases**

8. **Warnings that still exit `0` even with `--warn-as-error` (`src/filters/include_regex.rs:41-55`, `src/filters/exclude_regex.rs:41-56`, `src/filters/mtime_before.rs`, `mtime_after.rs`, `larger_size.rs`, `smaller_size.rs`, `src/lua/event.rs:95-137`). Reproduced.** Key-regex runtime errors (e.g., `fancy_regex` backtracking limit), timestamp conversion errors, negative sizes, and Lua `on_event` errors/timeouts log `warn!` without calling `set_warning()`. Both a key-regex backtrack error (safely skipped deletion) and a Lua event callback throwing `error(...)` exited `0` with `--warn-as-error`. (By contrast, regex runtime errors in content-type/metadata/tag filters abort with exit `1`.)
9. **Express One Zone `--batch-size` override warning is dropped in the CLI (`src/config/args/mod.rs:776`, `src/bin/s3rm/main.rs:38-44`). Reproduced.** `Config::try_from` emits `tracing::warn!` before `main()` initializes tracing, so the override warning is never printed on CLI runs.
10. **Express One Zone `--xa-s3` ARN + profile `s3.addressing_style = path` mismatch (`src/types/mod.rs:484-513`, `src/storage/s3/client_builder.rs:58-90,413`).** `resolve_force_path_style` skips profile `addressing_style = path` only when `bucket.starts_with("arn:")`, but `split_bucket_and_prefix` strips `s3express` access-point ARNs to `<name>--xa-s3` beforehand. Profiles setting `addressing_style = path` therefore still apply path-style addressing to Express One Zone targets, which AWS S3 Express One Zone rejects (causing an API failure, not wrong deletions).
11. **`AWS_REGION` ignored with static access keys and no `--target-region` (`src/storage/s3/client_builder.rs:248-265`).** In `S3Credentials::Credentials` mode, `build_region_provider()` consults only profile files (`ProfileFileRegionProvider`), not `AWS_REGION` / `AWS_DEFAULT_REGION` environment variables (unlike `FromEnvironment` mode).
12. **Confirmation prompt and dry-run visibility gaps (`src/safety/mod.rs:65-115,241`).** The confirmation prompt displays only the target URI — omitting `--delete-all-versions`, `--keep-latest-only`, `--filter-delete-marker-only`, and active filters — and tells the user deleted objects cannot be recovered *"if versioning is not enabled"* even when `--delete-all-versions` permanently removes versions. Line 241 reports `(no TTY)` even when triggered by `json_tracing` on a TTY. With `--dry-run -q` or `RUST_LOG=error`, the preview list is suppressed while exiting `0` (documented in README).
13. **Summary count and retry edge cases (`src/deleter/mod.rs:365-416,630-638`, `src/deleter/single.rs:68-92`, `src/deleter/batch.rs:55-64`).**
    - A whole-batch `DeleteObjects` API error exits `1` without incrementing `stats_failed_objects` or emitting `DeleteError` / `DELETE_FAILED` events for objects in that batch.
    - When `--max-delete` is reached, the limit is never exceeded, but sibling workers discard already-buffered objects on cancellation (potentially deleting between `0` and `max_delete` objects when `worker_size > 1` and `batch_size > 1`), and hitting the threshold emits `DeleteError` (`error=N` in the CLI summary) and sets `has_warning` (exit `3`, or `1` with `--warn-as-error`) without incrementing `stats_failed_objects`.
    - In single-object mode (`--batch-size 1`), `SingleDeleter` records every `DeleteObject` failure as a per-object warning (exit `3` unless `--warn-as-error`) and never applies `--force-retry-count`. In `BatchDeleter`, `is_retryable_error_code` treats `"unknown"` (error entries missing `<code>`) as retryable.
14. **Lua sandbox and timeout bypasses (`src/lua/engine.rs:55-58,92-97`, `src/lua/filter.rs:90-118`, `src/config/args/mod.rs:823-863`). Reproduced.**
    - Top-level Lua script code runs during `Config::try_from` (before confirmation prompts and before non-TTY exit `2`) with no timeout hook installed.
    - Default safe mode (`StdLib::ALL_SAFE ^ (StdLib::OS | StdLib::IO)`) retains `StdLib::BASE`, including `dofile` and `loadfile`; reproduced executing an external local `.lua` file from a safe-mode filter script.
    - The 1,000-instruction timeout hook raises a catchable `RuntimeError`; reproduced a `pcall` loop running 380 ms under `--lua-callback-timeout 50` and returning normally (exit `0`).
15. **Parallel listing semaphore and loop-guard scope (`src/storage/s3/mod.rs:750-835`).** Parent listing tasks drop their semaphore permit before spawning sub-prefix tasks and do not re-acquire one for subsequent pages of the same prefix, allowing concurrent list requests to exceed `--max-parallel-listings`. The pagination loop guard checks only equality against the immediately preceding token/marker pair, not earlier pages.
16. **Library API unvalidated paths and doc/example inaccuracies (`src/config/mod.rs:135-144`, `src/pipeline.rs:137,181-188,358,809-819`, `src/types/mod.rs:236`, `src/lib.rs:59`, `README.md:1187`, `examples/library_usage.rs:82,114`).** `Config::for_target` sets `force = true` and bypasses CLI validation (`worker_size = 0` silently deletes nothing; `rate_limit_objects < batch_size` can panic in `leaky_bucket::RateLimiter::acquire`; `delete_all_versions` on an unversioned bucket silently clears the flag unless `keep_latest_only` or `delete_marker_only` is set). `get_deletion_stats().duration` is always `0` (including in `examples/library_usage.rs:114`), and `examples/library_usage.rs:82` hardcodes `dry_run = false` when registering its event callback. Declining confirmation via `DeletionPipeline::run()` sets `has_error() == true`. `README.md:1187` and `src/lib.rs:59` claim an unread stats channel "stalls" the pipeline, whereas `src/pipeline.rs:137` uses `async_channel::unbounded()` (unbounded memory growth, not stall). `src/pipeline.rs:809-819` duplicates items 1 and 2 in its filter-order doc comment.

#### 4. What the Test Suite Establishes — and Its Gaps

**Verified strengths:**

- **Independent post-run S3 verification in E2E tests:** Of the 144 `#[tokio::test]` functions across 18 `tests/e2e_*.rs` files, **126** query S3 after the run via an independent `aws_sdk_s3::Client` (`TestHelper`), including exact remaining version ID assertions in `e2e_keep_latest_only.rs`, `e2e_delete_marker_only.rs`, and `e2e_versioning.rs`. Covered behaviors include prefix boundary safety (`data/` vs `data-archive/`), special-character prefixes (`?`, `#`, `%`, `..`), dry-run non-deletion, bucket-policy `AccessDenied` partial failures, `--if-match` concurrent overwrite race, delete-marker exclusion under size/metadata filters, suspended-versioning purges, Express One Zone `--x-s3` buckets, and 5,000-object / 1,000×2-version runs.
- **Unit and subprocess coverage:** Local tests verify zero delete API calls in dry-run, `BatchDeleter::reconcile()` on malformed/ambiguous/keyless/foreign-key responses, HTTP-level pagination and loop guards via an in-memory `MockS3Http` connector, v1.10.0 removed env-var rejection and custom `--aws-config-file` / `AWS_PROFILE` error handling, `SafetyChecker` confirmation logic, closed-pipe handling (`cli_broken_pipe`), and Unix `SIGINT` exit code `130` against a local fake S3 server (`cli_sigint_exit_code`).

**Verified weaknesses and gaps:**

- **Mock-only test inflation:** **151 of 1,116 library tests** exercise only test-local mock structs rather than production code (`80` in `src/pipeline.rs`, `25` in `src/property_tests/optimistic_locking_properties.rs`, `14` in `src/lister.rs`, `12` in `src/filters/mod.rs`, `12` in `src/property_tests/versioning_properties.rs`, `8` in `src/deleter/tests.rs`), and 14 tests in `src/storage/s3/mod.rs` rely on failing real TCP/TLS connections to `https://localhost:9000` instead of `MockS3Http`.
- **Defective or non-verifying tests found:**
  - `test_lister_emits_exactly_storage_objects` (`src/property_tests/filter_properties.rs:118`): discards `rt.block_on(...)` with `let _ =`, so its `prop_assert_eq!` assertions cannot fail.
  - `prop_failure_does_not_stop_pipeline` (`src/property_tests/retry_properties.rs:284-324`): never runs a pipeline; only increments `DeletionStatsReport` counters directly.
  - `warn_as_error_true_single_deleter_failure_cancels` (`src/deleter/tests.rs:3369-3407`): sets `config.batch_size = 2`, testing `BatchDeleter` instead of `SingleDeleter`.
  - `object_deleter_single_mode_sdk_error_preserves_error_code_in_event` (`src/deleter/tests.rs:6401-6442`): registers no `EventCallback` and checks no events or error codes.
  - `pipeline_safety_check_cancelled` (`src/pipeline.rs:1808-1842`): sets `force = true` and contains zero assertions.
  - `test_configuration_precedence` (`src/config/args/tests.rs:912-931`): sets no environment variables, so precedence is never tested.
  - `e2e_single_deleter_partial_failure_error_code_in_events` and `e2e_batch_deleter_error_code_in_events` (`tests/e2e_error.rs:554,645`): guard assertions with `if let Some(ref error_msg)`, which passes silently if `error_message` is `None`.
  - `e2e_lua_filter_with_event_callback` (`tests/e2e_combined.rs:352`): uses a no-op Lua event script without checking that it ran; `e2e_5k_hierarchy_delete_without_prefix` (`tests/e2e_listing.rs:688,850`) wraps all 5,000 keys under `"root/"` despite comments stating no wrapping prefix.
- **Smoke-only E2E tests:** All 3 tests in `tests/e2e_retry.rs` inject zero faults or timeouts; all 5 in `tests/e2e_performance.rs` measure no elapsed time or rate; all 7 in `tests/e2e_tracing.rs` capture no log output; `e2e_force_flag_skips_confirmation` (`tests/e2e_safety.rs`) tests the library path where no prompt exists; and 0 of 144 E2E tests assert `!result.has_panic`.
- **Untested scenarios:** Zero E2E tests invoke the CLI binary for a real AWS deletion (`e2e_exit_codes` tests only an unknown flag and `--dry-run`); zero E2E tests cover v1.9/v1.10 `--xa-s3` ARNs, `--aws-config-file` without `--target-profile`, removed env vars, or profile `addressing_style = path` / `[services ...]` `endpoint_url`; all `--max-delete` E2E tests use `--batch-size 1`; and no tests cover batch-mode `--if-match` mismatches, >5,000 objects, real throttling/5xx retries, Object Lock or MFA delete, `version_id = "null"` post-suspension objects, non-latest delete markers under `--keep-latest-only`, process exit codes `3` and `101`, interactive TTY prompts end-to-end, Windows Ctrl+C, or non-AWS S3-compatible storage services. CI (`.github/workflows/ci.yml`) runs unit/property/CLI tests across 7 targets, does not run E2E tests, and does not run `cargo test --no-default-features`.

#### Conclusion: can s3rm be relied on?

**For readers who are not software engineers:** a deletion tool is reliable if it removes only the files you asked it to remove, refuses to guess when something looks wrong, and tells you clearly when a problem occurs.

**Yes, for routine cleanup on Amazon S3 via the command-line tool when you follow basic precautions — and no, not as a standalone safety net for irreplaceable data.**

Here is what inspecting every line of v1.10.0 actually shows:

- **What works in your favor:** Reading the entire codebase found no bug that invents file paths, alters prefixes, deletes files during `--dry-run`, bypasses confirmation without `--force`, or deletes more than `--max-delete`. Compared to v1.9.0, v1.10.0 closed two significant operational hazards: all 30 old safety/filter/scope environment variables (such as `FORCE`, `DRY_RUN`, `DELETE_ALL_VERSIONS`, `MAX_DELETE`, and `FILTER_*`) are now rejected with an error instead of silently changing what gets deleted, and `--aws-config-file` / `--aws-shared-credentials-file` are now validated and applied even without `--target-profile`. When standard filters or batch responses encounter missing or contradictory data, the code generally keeps the file, records a failure, or exits with a non-zero status.
- **Where it can still go wrong:** Concrete defects remain. Tag and metadata regex filters compare against percent-encoded text (and treat untagged files as empty text rather than "no tags"), which can silently delete files you meant to protect unless you inspect `--dry-run` output first. In the Rust library API, setting `config.filter_callback_lua_script` as shown in the documentation silently runs with no filter and deletes all matching keys. Against non-AWS S3-compatible services — which have zero test coverage — missing ETags, missing Version IDs, missing sizes, or faulty listings can trigger unconditional deletes, versionless deletes, panics after deletion, or deletions outside the requested prefix. Pre-built Linux musl static binaries also abort immediately on any panic instead of running the panic-catching shutdown path, and certain filter/event warnings still exit `0` even with `--warn-as-error`.
- **What no review can prove:** Both s3rm and this review were generated by AI, third-party dependencies were not audited line-by-line, and the 144 live-AWS tests were not executed during this review. Even when a deletion tool works as intended, deleting from an unversioned bucket is permanent, and files added or modified between a `--dry-run` preview and the real run can still be deleted.

**Practical precautions before running a real deletion:**

1. Run the exact command with `--dry-run` first and inspect the listed keys (do not pass `-q`, and ensure `RUST_LOG` does not suppress `INFO` logs).
2. End folder prefixes with `/` (for example `s3://my-bucket/logs/` rather than `s3://my-bucket/logs`), and verify tag/metadata regexes against percent-encoded values in `--dry-run`.
3. Keep S3 Bucket Versioning enabled on important buckets, scope IAM permissions strictly to the intended bucket and prefix, and use `--delete-all-versions` only when permanent destruction is intended.
4. Set `--max-delete` as a hard upper bound ("at most N"), and check the exit code (`0` is the only clean completion, though it does not rule out defects 1–3 or 8).
5. In Rust applications, prefer `build_config_from_args` or register callbacks directly on `filter_manager` / `event_manager` rather than setting `filter_callback_lua_script` on `Config`.

**Rating: 7 out of 10.**

| | Factual basis |
|---|---|
| Strengths | No code path found that invents/normalizes keys or deletes during `--dry-run` or beyond `--max-delete`; v1.10.0 actively rejects all 30 removed safety/filter/scope env vars and properly validates/wires custom AWS config and credentials files across all credential modes; conservative batch-response reconciliation, pagination loop guards, delete-marker protection, and strict Lua boolean checks; 1,198 local `--all-features` tests pass with 0 clippy warnings and clean `cargo deny`. |
| Deductions | Tag/metadata percent-encoding and untagged-as-empty-string behavior can silently delete intended-to-keep objects; documented Rust library `filter_callback_lua_script` field is silently ignored; `--if-match`, versioned deletes, and listing have no client-side guard against missing ETag/VersionId or out-of-prefix keys; Linux musl releases use `panic = "abort"`; `cargo test --no-default-features` has 1 failing test; key-regex and Lua-event warnings exit `0` even under `--warn-as-error`; Lua safe-mode retains `dofile`/`loadfile` and `pcall` bypasses callback timeout; test suite contains 151 mock-only tests and zero live-AWS CLI deletion or S3-compatible tests. |

This rating reflects v1.10.0 as a whole (the CLI on standard Amazon S3 with `--dry-run` verification is stronger than the unvalidated Rust library API or use against untested S3-compatible services).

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
