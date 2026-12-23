use super::*;
use crate::config::Config;
use crate::test_utils::init_dummy_tracing_subscriber;
use proptest::prelude::*;

// ---------------------------------------------------------------------------
// Basic parsing tests
// ---------------------------------------------------------------------------

#[test]
fn parse_minimal_args() {
    init_dummy_tracing_subscriber();

    let args = vec!["s3rm", "s3://my-bucket/prefix/"];
    let cli = parse_from_args(args).unwrap();
    assert_eq!(cli.target, "s3://my-bucket/prefix/");
    assert!(!cli.dry_run);
    assert!(!cli.force);
}

#[test]
fn positional_target_has_no_env_binding() {
    init_dummy_tracing_subscriber();

    use clap::CommandFactory;
    let command = CLIArgs::command();
    let target = command
        .get_arguments()
        .find(|arg| arg.get_id() == "target")
        .unwrap();
    assert!(
        target.get_env().is_none(),
        "the positional target argument must not read the TARGET environment variable"
    );
}

#[test]
fn parse_dry_run_long() {
    let args = vec!["s3rm", "s3://bucket/", "--dry-run"];
    let cli = parse_from_args(args).unwrap();
    assert!(cli.dry_run);
}

#[test]
fn parse_dry_run_short() {
    let args = vec!["s3rm", "s3://bucket/", "-d"];
    let cli = parse_from_args(args).unwrap();
    assert!(cli.dry_run);
}

#[test]
fn parse_force_long() {
    let args = vec!["s3rm", "s3://bucket/", "--force"];
    let cli = parse_from_args(args).unwrap();
    assert!(cli.force);
}

#[test]
fn parse_force_short() {
    let args = vec!["s3rm", "s3://bucket/", "-f"];
    let cli = parse_from_args(args).unwrap();
    assert!(cli.force);
}

#[test]
fn parse_delete_all_versions() {
    let args = vec!["s3rm", "s3://bucket/", "--delete-all-versions"];
    let cli = parse_from_args(args).unwrap();
    assert!(cli.delete_all_versions);
}

#[test]
fn parse_max_delete() {
    let args = vec!["s3rm", "s3://bucket/", "--max-delete", "5000"];
    let cli = parse_from_args(args).unwrap();
    assert_eq!(cli.max_delete, Some(5000));
}

#[test]
fn parse_batch_size() {
    let args = vec!["s3rm", "s3://bucket/", "--batch-size", "500"];
    let cli = parse_from_args(args).unwrap();
    assert_eq!(cli.batch_size, 500);
}

#[test]
fn parse_worker_size() {
    let args = vec!["s3rm", "s3://bucket/", "--worker-size", "100"];
    let cli = parse_from_args(args).unwrap();
    assert_eq!(cli.worker_size, 100);
}

#[test]
fn parse_filter_options() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-include-regex",
        ".*\\.log$",
        "--filter-exclude-regex",
        "^temp/",
        "--filter-smaller-size",
        "1024",
        "--filter-larger-size",
        "100",
    ];
    let cli = parse_from_args(args).unwrap();
    assert_eq!(cli.filter_include_regex.as_deref(), Some(".*\\.log$"));
    assert_eq!(cli.filter_exclude_regex.as_deref(), Some("^temp/"));
    assert_eq!(cli.filter_smaller_size.as_deref(), Some("1024"));
    assert_eq!(cli.filter_larger_size.as_deref(), Some("100"));
}

#[test]
fn parse_filter_size_human_readable() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-smaller-size",
        "64MiB",
        "--filter-larger-size",
        "1GiB",
    ];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert_eq!(config.filter_config.smaller_size, Some(64 * 1024 * 1024));
    assert_eq!(config.filter_config.larger_size, Some(1024 * 1024 * 1024));
}

#[test]
fn parse_aws_config_options() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--target-profile",
        "prod",
        "--target-region",
        "us-west-2",
        "--target-endpoint-url",
        "https://minio.local:9000",
        "--target-force-path-style",
    ];
    let cli = parse_from_args(args).unwrap();
    assert_eq!(cli.target_profile.as_deref(), Some("prod"));
    assert_eq!(cli.target_region.as_deref(), Some("us-west-2"));
    assert_eq!(
        cli.target_endpoint_url.as_deref(),
        Some("https://minio.local:9000")
    );
    assert!(cli.target_force_path_style);
}

#[test]
fn parse_logging_options() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "-vvv",
        "--json-tracing",
        "--force",
        "--disable-color-tracing",
    ];
    let cli = parse_from_args(args).unwrap();
    assert!(cli.json_tracing);
    assert!(cli.force);
    assert!(cli.disable_color_tracing);
}

// JSON logging cannot show the confirmation prompt, so it needs an option that
// runs without one: --force or --dry-run.
#[test]
fn json_tracing_is_accepted_with_dry_run() {
    for dry_run_flag in ["--dry-run", "-d"] {
        let cli =
            parse_from_args(vec!["s3rm", "s3://bucket/", "--json-tracing", dry_run_flag]).unwrap();
        assert!(cli.json_tracing);
        assert!(cli.dry_run);
        assert!(!cli.force);

        let config = Config::try_from(cli).unwrap();
        assert!(config.dry_run);
        assert!(!config.force);
        assert!(config.tracing_config.unwrap().json_tracing);
    }
}

#[test]
fn json_tracing_is_accepted_with_force() {
    for force_flag in ["--force", "-f"] {
        let cli =
            parse_from_args(vec!["s3rm", "s3://bucket/", "--json-tracing", force_flag]).unwrap();
        assert!(cli.json_tracing);
        assert!(cli.force);
        assert!(!cli.dry_run);
    }
}

#[test]
fn json_tracing_alone_is_rejected() {
    let err = parse_from_args(vec!["s3rm", "s3://bucket/", "--json-tracing"]).unwrap_err();
    assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
}

#[test]
fn dry_run_still_conflicts_with_force() {
    for args in [
        vec!["s3rm", "s3://bucket/", "--dry-run", "--force"],
        vec![
            "s3rm",
            "s3://bucket/",
            "--json-tracing",
            "--dry-run",
            "--force",
        ],
    ] {
        let err = parse_from_args(args).unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }
}

#[test]
fn parse_retry_options() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--aws-max-attempts",
        "5",
        "--force-retry-count",
        "3",
        "--initial-backoff-milliseconds",
        "200",
    ];
    let cli = parse_from_args(args).unwrap();
    assert_eq!(cli.aws_max_attempts, 5);
    assert_eq!(cli.force_retry_count, 3);
    assert_eq!(cli.initial_backoff_milliseconds, 200);
}

#[test]
fn parse_timeout_options() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--operation-timeout-milliseconds",
        "30000",
        "--connect-timeout-milliseconds",
        "5000",
    ];
    let cli = parse_from_args(args).unwrap();
    assert_eq!(cli.operation_timeout_milliseconds, Some(30000));
    assert_eq!(cli.connect_timeout_milliseconds, Some(5000));
}

#[test]
fn parse_advanced_options() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--if-match",
        "--warn-as-error",
        "--max-keys",
        "500",
    ];
    let cli = parse_from_args(args).unwrap();
    assert!(cli.if_match);
    assert!(cli.warn_as_error);
    assert_eq!(cli.max_keys, 500);
}

#[test]
fn parse_invalid_target_no_s3_prefix() {
    let args = vec!["s3rm", "my-bucket/prefix"];
    let result = parse_from_args(args);
    assert!(result.is_err());
}

#[test]
fn parse_missing_target() {
    let args = vec!["s3rm"];
    let result = parse_from_args(args);
    assert!(result.is_err());
}

#[test]
fn config_from_empty_bucket_target_is_err() {
    init_dummy_tracing_subscriber();

    // "s3:///prefix" passes the clap value-parser (starts with "s3://" and is
    // longer than 5 chars) but has an empty bucket, so parse_target() rejects
    // it while building the Config.
    let args = vec!["s3rm", "s3:///prefix"];
    let cli = parse_from_args(args).unwrap();
    let result = Config::try_from(cli);
    assert!(result.is_err());
}

#[test]
fn parse_target_with_query_or_fragment_after_bucket_is_err() {
    // Without '/' after the bucket name, there is no prefix to attach '?' or '#' to.
    for target in [
        "s3://my-bucket?old",
        "s3://my-bucket#old",
        "s3://my-bucket?old/prefix",
        "s3://my-bucket#old/prefix",
    ] {
        let result = parse_from_args(vec!["s3rm", target]);
        assert!(result.is_err(), "target: {target}");
    }
}

#[test]
fn config_from_query_or_fragment_bucket_target_is_err() {
    init_dummy_tracing_subscriber();

    // CLIArgs fields are public, so the target can be changed after clap validated it.
    let mut cli = parse_from_args(vec!["s3rm", "s3://my-bucket/prefix"]).unwrap();
    cli.target = "s3://my-bucket?old".to_string();
    assert!(Config::try_from(cli).is_err());
}

#[test]
fn config_target_prefix_is_literal() {
    init_dummy_tracing_subscriber();

    // The prefix is used as given: '?' and '#' are part of it, percent escapes are not
    // decoded, and "." / ".." segments are not collapsed.
    let cases = [
        ("s3://test-bucket/data#old/", "data#old/"),
        ("s3://test-bucket/data?old/", "data?old/"),
        ("s3://test-bucket/data#", "data#"),
        ("s3://test-bucket/data?", "data?"),
        ("s3://test-bucket/a?b#c?d#e/", "a?b#c?d#e/"),
        ("s3://test-bucket/a#b?c/", "a#b?c/"),
        ("s3://test-bucket/#top", "#top"),
        ("s3://test-bucket/?top", "?top"),
        (
            "s3://test-bucket/dir/こんにちは#☃?x y/",
            "dir/こんにちは#☃?x y/",
        ),
        ("s3://test-bucket/a%23b%3Fc#d", "a%23b%3Fc#d"),
        ("s3://test-bucket/%FF", "%FF"),
        ("s3://test-bucket/100%", "100%"),
        ("s3://test-bucket/a%20b c", "a%20b c"),
        ("s3://test-bucket/a/../b", "a/../b"),
        ("s3://test-bucket/./a/./b/", "./a/./b/"),
        ("s3://test-bucket/a?x/../y#%2e%2e/z", "a?x/../y#%2e%2e/z"),
        ("s3://test-bucket/dir\\file", "dir\\file"),
        ("s3://test-bucket//", "/"),
        ("s3://test-bucket/", ""),
        ("s3://test-bucket", ""),
    ];

    for (target, expected_prefix) in cases {
        let cli = parse_from_args(vec!["s3rm", target]).unwrap();
        let config = Config::try_from(cli).unwrap();
        let StoragePath::S3 { bucket, prefix } = config.target;
        assert_eq!(bucket, "test-bucket", "target: {target}");
        assert_eq!(prefix, expected_prefix, "target: {target}");
    }
}

#[test]
fn check_s3_target_accepts_bucket_and_literal_prefix() {
    for target in [
        "s3://my-bucket",
        "s3://my-bucket/",
        "s3://my-bucket/prefix",
        "s3://my-bucket/data#old/",
        "s3://my-bucket/data?old/",
        "s3://my-bucket/#top",
        "s3://my-bucket/?top",
        "s3://my-bucket/a/b?c#d",
    ] {
        assert_eq!(check_s3_target(target).unwrap(), target, "target: {target}");
    }
}

#[test]
fn check_s3_target_rejects_query_or_fragment_in_bucket() {
    for target in [
        "s3://my-bucket?old",
        "s3://my-bucket#old",
        "s3://my-bucket?",
        "s3://my-bucket#",
        "s3://?",
        "s3://#",
        "s3://my-bucket?old/prefix",
        "s3://my-bucket#old/prefix",
        "s3://my-bucket?a#b/prefix?x#y",
    ] {
        assert_eq!(
            check_s3_target(target).unwrap_err(),
            ERROR_MESSAGE_INVALID_TARGET,
            "target: {target}"
        );
    }
}

#[test]
fn check_s3_target_rejects_non_s3_and_empty() {
    for target in ["", "s3://", "s3:/", "my-bucket", "http://my-bucket/x"] {
        assert_eq!(
            check_s3_target(target).unwrap_err(),
            ERROR_MESSAGE_INVALID_TARGET,
            "target: {target:?}"
        );
    }
}

#[test]
fn has_query_or_fragment_in_bucket_checks_only_the_bucket() {
    assert!(has_query_or_fragment_in_bucket("bucket?x"));
    assert!(has_query_or_fragment_in_bucket("bucket#x"));
    assert!(has_query_or_fragment_in_bucket("bucket?x/prefix"));
    assert!(has_query_or_fragment_in_bucket("?"));

    assert!(!has_query_or_fragment_in_bucket("bucket"));
    assert!(!has_query_or_fragment_in_bucket("bucket/"));
    assert!(!has_query_or_fragment_in_bucket("bucket/a?b#c"));
    assert!(!has_query_or_fragment_in_bucket("/?#"));
    assert!(!has_query_or_fragment_in_bucket(""));
}

#[test]
fn parse_target_with_query_or_fragment_error_is_value_validation() {
    let error = parse_from_args(vec!["s3rm", "s3://my-bucket?old"]).unwrap_err();
    assert_eq!(error.kind(), clap::error::ErrorKind::ValueValidation);
    assert!(
        error.to_string().contains(ERROR_MESSAGE_INVALID_TARGET),
        "error: {error}"
    );
}

#[test]
fn config_from_query_or_fragment_bucket_target_error_message() {
    init_dummy_tracing_subscriber();

    for target in ["s3://my-bucket?old", "s3://my-bucket#old/prefix"] {
        let mut cli = parse_from_args(vec!["s3rm", "s3://my-bucket/prefix"]).unwrap();
        cli.target = target.to_string();
        assert_eq!(
            Config::try_from(cli).unwrap_err(),
            ERROR_MESSAGE_INVALID_TARGET,
            "target: {target}"
        );
    }
}

fn long_help_of(arg_id: &str) -> String {
    use clap::CommandFactory;
    CLIArgs::command()
        .get_arguments()
        .find(|arg| arg.get_id() == arg_id)
        .unwrap_or_else(|| panic!("argument not found: {arg_id}"))
        .get_long_help()
        .unwrap_or_else(|| panic!("argument has no long help: {arg_id}"))
        .to_string()
}

const SIZE_SUFFIX_BITS_NOTE: &str =
    "A suffix ending in a lowercase b means bits, not bytes (e.g. 8Mb = 1MB).";

#[test]
fn filter_size_help_documents_case_sensitive_suffix() {
    for arg_id in ["filter_smaller_size", "filter_larger_size"] {
        let help = long_help_of(arg_id);
        assert!(help.contains(SIZE_SUFFIX_BITS_NOTE), "{arg_id}: {help}");
        assert!(
            help.contains("Supported suffixes: KB, KiB, MB, MiB, GB, GiB, TB, TiB"),
            "{arg_id}: {help}"
        );
    }
}

#[cfg(feature = "lua_support")]
#[test]
fn lua_vm_memory_limit_help_documents_case_sensitive_suffix() {
    let help = long_help_of("lua_vm_memory_limit");
    assert!(help.contains(SIZE_SUFFIX_BITS_NOTE), "{help}");
    assert!(help.contains("Set to 0 for no limit."), "{help}");
}

// The help text example must match what the parser does.
#[test]
fn filter_size_lowercase_b_suffix_is_bits() {
    init_dummy_tracing_subscriber();

    let cli = parse_from_args(vec![
        "s3rm",
        "s3://bucket/",
        "--filter-larger-size",
        "8Mb",
        "--filter-smaller-size",
        "8Mib",
    ])
    .unwrap();
    let config = Config::try_from(cli).unwrap();
    assert_eq!(config.filter_config.larger_size, Some(1_000_000));
    assert_eq!(config.filter_config.smaller_size, Some(1024 * 1024));

    let cli = parse_from_args(vec![
        "s3rm",
        "s3://bucket/",
        "--filter-larger-size",
        "8MB",
        "--filter-smaller-size",
        "8MiB",
    ])
    .unwrap();
    let config = Config::try_from(cli).unwrap();
    assert_eq!(config.filter_config.larger_size, Some(8_000_000));
    assert_eq!(config.filter_config.smaller_size, Some(8 * 1024 * 1024));
}

#[cfg(feature = "lua_support")]
#[test]
fn lua_vm_memory_limit_lowercase_b_suffix_is_bits() {
    init_dummy_tracing_subscriber();

    let cli =
        parse_from_args(vec!["s3rm", "s3://bucket/", "--lua-vm-memory-limit", "8Mb"]).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert_eq!(config.lua_vm_memory_limit, 1_000_000);

    let cli =
        parse_from_args(vec!["s3rm", "s3://bucket/", "--lua-vm-memory-limit", "8MB"]).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert_eq!(config.lua_vm_memory_limit, 8_000_000);
}

// ---------------------------------------------------------------------------
// Config::try_from tests
// ---------------------------------------------------------------------------

#[test]
fn config_from_minimal_args() {
    init_dummy_tracing_subscriber();

    let args = vec!["s3rm", "s3://my-bucket/prefix/"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();

    let StoragePath::S3 { bucket, prefix } = &config.target;
    assert_eq!(bucket, "my-bucket");
    assert_eq!(prefix, "prefix/");
    assert!(!config.dry_run);
    assert!(!config.force);
    assert_eq!(config.batch_size, 200);
    assert_eq!(config.worker_size, 16);
}

#[test]
fn config_from_full_args() {
    init_dummy_tracing_subscriber();

    let args = vec![
        "s3rm",
        "s3://bucket/logs/",
        "--dry-run",
        "--batch-size",
        "500",
        "--worker-size",
        "50",
        "--delete-all-versions",
        "--max-delete",
        "10000",
        "--filter-include-regex",
        ".*\\.log$",
    ];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();

    assert!(config.dry_run);
    assert!(!config.force);
    assert_eq!(config.batch_size, 500);
    assert_eq!(config.worker_size, 50);
    assert!(config.delete_all_versions);
    assert_eq!(config.max_delete, Some(10000));
    assert!(config.filter_config.include_regex.is_some());
}

#[test]
fn parse_rejects_batch_size_zero() {
    let args = vec!["s3rm", "s3://bucket/", "--batch-size", "0"];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_rejects_batch_size_too_large() {
    let args = vec!["s3rm", "s3://bucket/", "--batch-size", "1001"];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_rejects_worker_size_zero() {
    let args = vec!["s3rm", "s3://bucket/", "--worker-size", "0"];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_rejects_max_delete_zero() {
    let args = vec!["s3rm", "s3://bucket/", "--max-delete", "0"];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_rejects_max_keys_zero() {
    let args = vec!["s3rm", "s3://bucket/", "--max-keys", "0"];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_rejects_max_keys_too_large() {
    let args = vec!["s3rm", "s3://bucket/", "--max-keys", "32768"];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_rejects_rate_limit_objects_below_minimum() {
    let args = vec!["s3rm", "s3://bucket/", "--rate-limit-objects", "9"];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn config_rejects_rate_limit_below_batch_size() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--rate-limit-objects",
        "50",
        "--batch-size",
        "200",
    ];
    let cli = parse_from_args(args).unwrap();
    let result = Config::try_from(cli);
    assert!(result.is_err());
    assert!(
        result.unwrap_err().contains(
            "--rate-limit-objects (50) must be greater than or equal to --batch-size (200)"
        )
    );
}

#[test]
fn config_accepts_rate_limit_equal_to_batch_size() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--rate-limit-objects",
        "200",
        "--batch-size",
        "200",
    ];
    let cli = parse_from_args(args).unwrap();
    assert!(Config::try_from(cli).is_ok());
}

#[test]
fn parse_rejects_max_parallel_listings_zero() {
    let args = vec!["s3rm", "s3://bucket/", "--max-parallel-listings", "0"];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_rejects_object_listing_queue_size_zero() {
    let args = vec!["s3rm", "s3://bucket/", "--object-listing-queue-size", "0"];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_rejects_max_parallel_listing_max_depth_zero() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--max-parallel-listing-max-depth",
        "0",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn config_validates_invalid_regex() {
    let args = vec!["s3rm", "s3://bucket/", "--filter-include-regex", "[invalid"];
    // Regex validation now happens at parse time via value_parser
    let result = parse_from_args(args);
    assert!(result.is_err());
}

#[test]
fn config_express_onezone_defaults_batch_to_1() {
    let args = vec!["s3rm", "s3://my-bucket--x-s3/prefix/"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert_eq!(config.batch_size, 1);
}

// An access point for a directory bucket (`--xa-s3`) reaches Express One Zone
// objects too, so it gets the same defaults as the bucket name itself.
#[test]
fn config_express_onezone_access_point_defaults_batch_to_1() {
    let args = vec!["s3rm", "s3://myap--usw2-az1--xa-s3/prefix/"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert_eq!(config.batch_size, 1);
}

#[test]
fn config_express_onezone_access_point_with_parallel_listings_keeps_batch_size() {
    let args = vec![
        "s3rm",
        "s3://myap--usw2-az1--xa-s3/prefix/",
        "--allow-parallel-listings-in-express-one-zone",
    ];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert_eq!(config.batch_size, 200);
}

// Only the exact suffix counts.
#[test]
fn config_access_point_like_names_keep_default_batch_size() {
    for bucket in ["bucket-xa-s3", "bucket--xa-s3s", "bucket--xa-s3-extra"] {
        let target = format!("s3://{bucket}/prefix/");
        let cli = parse_from_args(vec!["s3rm", target.as_str()]).unwrap();
        let config = Config::try_from(cli).unwrap();
        assert_eq!(config.batch_size, 200, "{bucket}");
    }
}

#[test]
fn config_express_onezone_with_parallel_listings_keeps_batch_size() {
    let args = vec![
        "s3rm",
        "s3://my-bucket--x-s3/prefix/",
        "--allow-parallel-listings-in-express-one-zone",
    ];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert_eq!(config.batch_size, 200);
}

#[test]
fn config_tracing_config_none_when_silent() {
    let args = vec!["s3rm", "s3://bucket/", "-qq"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert!(config.tracing_config.is_none());
}

#[test]
fn config_tracing_config_info_with_verbose() {
    // WarnLevel default: no flag → Warn, -v → Info, -vv → Debug, -vvv → Trace
    let args = vec!["s3rm", "s3://bucket/", "-v"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert!(config.tracing_config.is_some());
    assert_eq!(
        config.tracing_config.unwrap().tracing_level,
        log::Level::Info
    );
}

#[test]
fn config_tracing_config_trace_with_very_verbose() {
    let args = vec!["s3rm", "s3://bucket/", "-vvv"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert!(config.tracing_config.is_some());
    assert_eq!(
        config.tracing_config.unwrap().tracing_level,
        log::Level::Trace
    );
}

#[test]
fn config_target_client_config_from_profile() {
    let args = vec!["s3rm", "s3://bucket/", "--target-profile", "myprofile"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    let client_config = config.target_client_config.unwrap();
    assert!(matches!(client_config.credential, S3Credentials::Profile(ref p) if p == "myprofile"));
}

#[test]
fn config_target_client_config_from_access_keys() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--target-access-key",
        "AKIA...",
        "--target-secret-access-key",
        "secret123",
    ];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    let client_config = config.target_client_config.unwrap();
    assert!(matches!(
        client_config.credential,
        S3Credentials::Credentials { .. }
    ));
}

#[test]
fn config_target_client_config_from_environment() {
    let args = vec!["s3rm", "s3://bucket/"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    let client_config = config.target_client_config.unwrap();
    assert!(matches!(
        client_config.credential,
        S3Credentials::FromEnvironment
    ));
}

#[test]
fn build_config_from_args_convenience() {
    init_dummy_tracing_subscriber();

    let args = vec!["s3rm", "s3://bucket/prefix/", "--dry-run"];
    let config = build_config_from_args(args).unwrap();
    assert!(config.dry_run);
    assert!(!config.force);
}

#[test]
fn dry_run_and_force_conflict() {
    let args = vec!["s3rm", "s3://bucket/prefix/", "--dry-run", "--force"];
    let result = build_config_from_args(args);
    assert!(
        result.is_err(),
        "--dry-run and --force should conflict at the CLI level"
    );
}

#[test]
fn build_config_from_args_error() {
    let args = vec!["s3rm"];
    let result = build_config_from_args(args);
    assert!(result.is_err());
}

#[test]
fn parse_human_bytes_mib() {
    assert_eq!(parse_human_bytes("64MiB").unwrap(), 64 * 1024 * 1024);
}

#[test]
fn parse_human_bytes_gib() {
    assert_eq!(parse_human_bytes("1GiB").unwrap(), 1024 * 1024 * 1024);
}

#[test]
fn parse_human_bytes_kib() {
    assert_eq!(parse_human_bytes("512KiB").unwrap(), 512 * 1024);
}

#[test]
fn parse_human_bytes_plain() {
    assert_eq!(parse_human_bytes("1000").unwrap(), 1000);
}

#[test]
fn parse_human_bytes_invalid() {
    assert!(parse_human_bytes("abc").is_err());
}

#[test]
fn parse_human_bytes_returns_u64() {
    // Verify the return type is u64, not usize
    let result: u64 = parse_human_bytes("1GiB").unwrap();
    assert_eq!(result, 1024 * 1024 * 1024);
}

#[test]
fn parse_human_bytes_large_value() {
    // 8 EiB — exceeds u32::MAX, verifying u64 return
    let result = parse_human_bytes("8EiB").unwrap();
    assert_eq!(result, 8 * 1024 * 1024 * 1024 * 1024 * 1024 * 1024);
}

#[test]
fn parse_human_bytes_zero() {
    assert_eq!(parse_human_bytes("0").unwrap(), 0);
}

#[test]
fn parse_human_bytes_one_byte() {
    assert_eq!(parse_human_bytes("1").unwrap(), 1);
}

#[test]
fn parse_human_bytes_tib() {
    assert_eq!(
        parse_human_bytes("2TiB").unwrap(),
        2 * 1024 * 1024 * 1024 * 1024
    );
}

// ---------------------------------------------------------------------------
// Property tests
// ---------------------------------------------------------------------------

// Feature: s3rm-rs, Property 33: Configuration Precedence
// **Validates: Requirements 8.1, 8.2, 8.3, 8.5**
proptest! {
    #![proptest_config(ProptestConfig {
        cases: 100,
        .. ProptestConfig::default()
    })]

    #[test]
    fn test_configuration_precedence(
        worker_size in 1u16..=100,
        batch_size in 1u16..=1000,
    ) {
        // CLI args should always take precedence.
        let args = vec![
            "s3rm".to_string(),
            "s3://bucket/".to_string(),
            "--worker-size".to_string(),
            worker_size.to_string(),
            "--batch-size".to_string(),
            batch_size.to_string(),
        ];
        let cli = parse_from_args(args).unwrap();
        let config = Config::try_from(cli).unwrap();
        prop_assert_eq!(config.worker_size, worker_size);
        prop_assert_eq!(config.batch_size, batch_size);
    }
}

// Feature: s3rm-rs, Property 38: Input Validation and Error Messages
// **Validates: Requirements 10.2**
proptest! {
    #![proptest_config(ProptestConfig {
        cases: 100,
        .. ProptestConfig::default()
    })]

    #[test]
    fn test_input_validation_rejects_invalid_targets(
        bad_prefix in "[a-z]{1,10}",
    ) {
        // Non-s3:// targets should be rejected
        let args = vec!["s3rm".to_string(), bad_prefix.clone()];
        let result = parse_from_args(args);
        prop_assert!(result.is_err());
    }

    #[test]
    fn test_input_validation_rejects_query_or_fragment_in_bucket(
        bucket_head in "[a-z][a-z0-9\\-]{0,10}",
        delimiter in "[?#]",
        bucket_tail in "[a-z0-9?#\\-]{0,10}",
        prefix in prop::option::of("[a-z0-9/?#%.]{0,20}"),
    ) {
        // '?' or '#' before the first '/' is never accepted, with or without a prefix.
        let target = match prefix {
            Some(prefix) => format!("s3://{bucket_head}{delimiter}{bucket_tail}/{prefix}"),
            None => format!("s3://{bucket_head}{delimiter}{bucket_tail}"),
        };
        let result = parse_from_args(vec!["s3rm".to_string(), target.clone()]);
        prop_assert!(result.is_err(), "target: {}", target);
    }

    #[test]
    fn test_input_validation_keeps_prefix_literal(
        bucket in "[a-z][a-z0-9\\-]{2,10}",
        prefix in "[a-zA-Z0-9/?#%. _\\-]{0,30}",
    ) {
        // Whatever follows the first '/' is the prefix, byte for byte.
        let target = format!("s3://{bucket}/{prefix}");
        let cli = parse_from_args(vec!["s3rm".to_string(), target.clone()]).unwrap();
        let config = Config::try_from(cli).unwrap();
        let StoragePath::S3 { bucket: parsed_bucket, prefix: parsed_prefix } = config.target;
        prop_assert_eq!(parsed_bucket, bucket, "target: {}", target);
        prop_assert_eq!(parsed_prefix, prefix, "target: {}", target);
    }

    #[test]
    fn test_input_validation_accepts_valid_targets(
        bucket in "[a-z][a-z0-9\\-]{2,10}",
        prefix in "[a-z0-9/]{0,20}",
    ) {
        let target = format!("s3://{bucket}/{prefix}");
        let args = vec!["s3rm".to_string(), target];
        let result = parse_from_args(args);
        prop_assert!(result.is_ok());
    }
}

// Feature: s3rm-rs, Property 39: Flag Alias Support
// **Validates: Requirements 10.4**
proptest! {
    #![proptest_config(ProptestConfig {
        cases: 50,
        .. ProptestConfig::default()
    })]

    #[test]
    fn test_flag_alias_dry_run(use_short in proptest::bool::ANY) {
        let flag = if use_short { "-d" } else { "--dry-run" };
        let args = vec!["s3rm", "s3://bucket/", flag];
        let cli = parse_from_args(args).unwrap();
        prop_assert!(cli.dry_run);
    }

    #[test]
    fn test_flag_alias_force(use_short in proptest::bool::ANY) {
        let flag = if use_short { "-f" } else { "--force" };
        let args = vec!["s3rm", "s3://bucket/", flag];
        let cli = parse_from_args(args).unwrap();
        prop_assert!(cli.force);
    }
}

// Feature: s3rm-rs, Property 40: Exit Code Mapping
// **Validates: Requirements 10.5, 13.4**
proptest! {
    #![proptest_config(ProptestConfig {
        cases: 50,
        .. ProptestConfig::default()
    })]

    #[test]
    fn test_exit_code_mapping_cancelled(
        deleted in 0u64..1000,
        failed in 0u64..1000,
    ) {
        use crate::types::error::S3rmError;
        // Cancelled always returns exit code 0
        let err = anyhow::anyhow!(S3rmError::Cancelled);
        prop_assert_eq!(crate::types::error::exit_code_from_error(&err), 0);
        prop_assert_eq!(S3rmError::Cancelled.exit_code(), 0);

        // PartialFailure always returns exit code 3, regardless of counts
        let partial_err = anyhow::anyhow!(S3rmError::PartialFailure { deleted, failed });
        prop_assert_eq!(crate::types::error::exit_code_from_error(&partial_err), 3);
    }

    #[test]
    fn test_exit_code_mapping_invalid_config(msg in "[a-z ]{1,20}") {
        use crate::types::error::S3rmError;
        let err = anyhow::anyhow!(S3rmError::InvalidConfig(msg));
        prop_assert_eq!(crate::types::error::exit_code_from_error(&err), 2);
    }

    #[test]
    fn test_exit_code_mapping_partial_failure(
        deleted in 0u64..1000,
        failed in 1u64..1000,
    ) {
        use crate::types::error::S3rmError;
        let err = anyhow::anyhow!(S3rmError::PartialFailure { deleted, failed });
        prop_assert_eq!(crate::types::error::exit_code_from_error(&err), 3);
    }
}

// Feature: s3rm-rs, Express One Zone Detection
// **Validates: Requirements 1.11**
//
// WHERE the target is an Express One Zone directory bucket (detected by the
// `--x-s3` bucket name suffix), THE S3rm_Tool SHALL automatically set
// batch_size to 1 unless explicitly overridden.
proptest! {
    #![proptest_config(ProptestConfig::with_cases(50))]

    #[test]
    fn prop_express_onezone_detection(
        bucket_base in "[a-z][a-z0-9]{2,10}",
        prefix in "[a-z0-9/]{0,20}",
    ) {
        // Buckets ending with --x-s3 must get batch_size=1
        let target = format!("s3://{bucket_base}--x-s3/{prefix}");
        let args = vec!["s3rm".to_string(), target];
        let cli = parse_from_args(args).unwrap();
        let config = Config::try_from(cli).unwrap();
        prop_assert_eq!(config.batch_size, 1, "Express One Zone must default batch_size to 1");
    }

    #[test]
    fn prop_non_express_keeps_defaults(
        bucket_base in "[a-z][a-z0-9]{2,10}",
        prefix in "[a-z0-9/]{0,20}",
    ) {
        // Normal buckets (no --x-s3 suffix) keep default batch_size=200
        let target = format!("s3://{bucket_base}/{prefix}");
        let args = vec!["s3rm".to_string(), target];
        let cli = parse_from_args(args).unwrap();
        let config = Config::try_from(cli).unwrap();
        prop_assert_eq!(config.batch_size, 200, "Non-Express bucket must keep default batch_size");
    }

    #[test]
    fn prop_express_onezone_override(
        bucket_base in "[a-z][a-z0-9]{2,10}",
        prefix in "[a-z0-9/]{0,20}",
    ) {
        // With --allow-parallel-listings-in-express-one-zone, batch_size stays default
        let target = format!("s3://{bucket_base}--x-s3/{prefix}");
        let args = vec![
            "s3rm".to_string(),
            target,
            "--allow-parallel-listings-in-express-one-zone".to_string(),
        ];
        let cli = parse_from_args(args).unwrap();
        let config = Config::try_from(cli).unwrap();
        prop_assert_eq!(config.batch_size, 200, "Express One Zone with override must keep default batch_size");
    }
}

// ---------------------------------------------------------------------------
// Dry-run tracing upgrade path tests
// (Covers cfg_if blocks in build_tracing_config for dry-run)
// ---------------------------------------------------------------------------

/// When dry-run is enabled with `-qq` (silent), the user's explicit quiet flags
/// should be respected — tracing stays silent even in dry-run mode.
#[test]
fn config_dry_run_respects_silent_mode() {
    let args = vec!["s3rm", "s3://bucket/", "--dry-run", "-qq"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    // -qq means silent; dry-run should not override explicit quiet flags
    assert!(config.tracing_config.is_none());
}

/// When dry-run is enabled with `-q` (Error only), the user's explicit quiet flag
/// should be respected — tracing stays at Error level even in dry-run mode.
#[test]
fn config_dry_run_respects_quiet_mode() {
    let args = vec!["s3rm", "s3://bucket/", "--dry-run", "-q"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    // -q means Error only; dry-run should not override explicit quiet flags
    assert!(config.tracing_config.is_some());
    assert_eq!(
        config.tracing_config.unwrap().tracing_level,
        log::Level::Error
    );
}

/// When dry-run is enabled with no verbosity flags (default Warn),
/// tracing should be upgraded to Info (since Warn < Info is false,
/// but the dry-run path should still ensure at minimum Info).
#[test]
fn config_dry_run_upgrades_warn_to_info() {
    // Default verbosity for WarnLevel is Warn, which is lower severity than Info.
    // log::Level ordering: Error=1, Warn=2, Info=3, Debug=4, Trace=5
    // "less than" in log::Level means lower numeric value (more severe).
    // Warn(2) < Info(3) is true in log ordering, so it should be upgraded.
    let args = vec!["s3rm", "s3://bucket/", "--dry-run"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert!(config.tracing_config.is_some());
    // Dry-run must ensure at least Info level
    assert!(config.tracing_config.unwrap().tracing_level >= log::Level::Info);
}

/// When dry-run is enabled with -vvv (Trace), tracing should stay at Trace.
#[test]
fn config_dry_run_does_not_downgrade_trace() {
    let args = vec!["s3rm", "s3://bucket/", "--dry-run", "-vvv"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert!(config.tracing_config.is_some());
    assert_eq!(
        config.tracing_config.unwrap().tracing_level,
        log::Level::Trace
    );
}

/// Express One Zone with explicit batch_size triggers the override warning path.
#[test]
fn config_express_onezone_overrides_explicit_batch_size() {
    let args = vec!["s3rm", "s3://bucket--x-s3/prefix/", "--batch-size", "500"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    // Explicit batch_size=500 should be overridden to 1 for Express One Zone
    assert_eq!(config.batch_size, 1);
}

/// Bucket-only target (no prefix) parses correctly.
#[test]
fn config_bucket_only_no_slash() {
    let args = vec!["s3rm", "s3://just-bucket"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    let StoragePath::S3 { bucket, prefix } = &config.target;
    assert_eq!(bucket, "just-bucket");
    assert!(prefix.is_empty());
}

/// Session token is passed to client config when using access keys.
#[test]
fn config_target_client_with_session_token() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--target-access-key",
        "AKIA123",
        "--target-secret-access-key",
        "secret",
        "--target-session-token",
        "session-tok",
    ];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    let client_config = config.target_client_config.unwrap();
    if let S3Credentials::Credentials { access_keys } = &client_config.credential {
        assert_eq!(access_keys.access_key, "AKIA123");
        assert_eq!(access_keys.secret_access_key, "secret");
        assert_eq!(access_keys.session_token.as_deref(), Some("session-tok"));
    } else {
        panic!("expected S3Credentials::Credentials");
    }
}

// ---------------------------------------------------------------------------
// --keep-latest-only CLI validation tests
// ---------------------------------------------------------------------------

#[test]
fn parse_keep_latest_only_with_delete_all_versions() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--keep-latest-only",
        "--delete-all-versions",
    ];
    let cli = parse_from_args(args).unwrap();
    assert!(cli.keep_latest_only);
    assert!(cli.delete_all_versions);
}

#[test]
fn parse_keep_latest_only_requires_delete_all_versions() {
    let args = vec!["s3rm", "s3://bucket/", "--keep-latest-only"];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_keep_latest_only_with_include_regex_allowed() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--keep-latest-only",
        "--delete-all-versions",
        "--filter-include-regex",
        ".*\\.log$",
    ];
    let cli = parse_from_args(args).unwrap();
    assert!(cli.keep_latest_only);
    assert_eq!(cli.filter_include_regex.as_deref(), Some(".*\\.log$"));
}

#[test]
fn parse_keep_latest_only_with_exclude_regex_allowed() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--keep-latest-only",
        "--delete-all-versions",
        "--filter-exclude-regex",
        "^temp/",
    ];
    let cli = parse_from_args(args).unwrap();
    assert!(cli.keep_latest_only);
    assert_eq!(cli.filter_exclude_regex.as_deref(), Some("^temp/"));
}

#[test]
fn parse_keep_latest_only_conflicts_with_include_content_type_regex() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--keep-latest-only",
        "--delete-all-versions",
        "--filter-include-content-type-regex",
        "text/.*",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_keep_latest_only_conflicts_with_exclude_content_type_regex() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--keep-latest-only",
        "--delete-all-versions",
        "--filter-exclude-content-type-regex",
        "image/.*",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_keep_latest_only_conflicts_with_include_metadata_regex() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--keep-latest-only",
        "--delete-all-versions",
        "--filter-include-metadata-regex",
        "key=value",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_keep_latest_only_conflicts_with_exclude_metadata_regex() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--keep-latest-only",
        "--delete-all-versions",
        "--filter-exclude-metadata-regex",
        "key=value",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_keep_latest_only_conflicts_with_include_tag_regex() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--keep-latest-only",
        "--delete-all-versions",
        "--filter-include-tag-regex",
        "env=prod",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_keep_latest_only_conflicts_with_exclude_tag_regex() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--keep-latest-only",
        "--delete-all-versions",
        "--filter-exclude-tag-regex",
        "env=dev",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_keep_latest_only_conflicts_with_size_filter() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--keep-latest-only",
        "--delete-all-versions",
        "--filter-larger-size",
        "1024",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_keep_latest_only_conflicts_with_smaller_size_filter() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--keep-latest-only",
        "--delete-all-versions",
        "--filter-smaller-size",
        "1024",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_keep_latest_only_conflicts_with_mtime_before() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--keep-latest-only",
        "--delete-all-versions",
        "--filter-mtime-before",
        "2023-01-01T00:00:00Z",
    ];
    assert!(parse_from_args(args).is_err());
}

#[cfg(feature = "lua_support")]
#[test]
fn parse_keep_latest_only_conflicts_with_filter_callback_lua_script() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--keep-latest-only",
        "--delete-all-versions",
        "--filter-callback-lua-script",
        "examples/filter.lua",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_keep_latest_only_conflicts_with_mtime_after() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--keep-latest-only",
        "--delete-all-versions",
        "--filter-mtime-after",
        "2023-01-01T00:00:00Z",
    ];
    assert!(parse_from_args(args).is_err());
}

// ---------------------------------------------------------------------------
// --filter-delete-marker-only conflicts with attribute filters
//
// A delete marker has no size, content type, metadata, or tags, so combining
// --filter-delete-marker-only with any of those filters would select nothing.
// The argument parser rejects the combination. Modification-time and key-regex
// filters still apply to markers, so those combinations are accepted.
// ---------------------------------------------------------------------------

#[test]
fn parse_delete_marker_only_conflicts_with_include_content_type_regex() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-delete-marker-only",
        "--delete-all-versions",
        "--filter-include-content-type-regex",
        "text/.*",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_delete_marker_only_conflicts_with_exclude_content_type_regex() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-delete-marker-only",
        "--delete-all-versions",
        "--filter-exclude-content-type-regex",
        "image/.*",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_delete_marker_only_conflicts_with_include_metadata_regex() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-delete-marker-only",
        "--delete-all-versions",
        "--filter-include-metadata-regex",
        "key=value",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_delete_marker_only_conflicts_with_exclude_metadata_regex() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-delete-marker-only",
        "--delete-all-versions",
        "--filter-exclude-metadata-regex",
        "key=value",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_delete_marker_only_conflicts_with_include_tag_regex() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-delete-marker-only",
        "--delete-all-versions",
        "--filter-include-tag-regex",
        "env=prod",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_delete_marker_only_conflicts_with_exclude_tag_regex() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-delete-marker-only",
        "--delete-all-versions",
        "--filter-exclude-tag-regex",
        "env=dev",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_delete_marker_only_conflicts_with_larger_size_filter() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-delete-marker-only",
        "--delete-all-versions",
        "--filter-larger-size",
        "1024",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_delete_marker_only_conflicts_with_smaller_size_filter() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-delete-marker-only",
        "--delete-all-versions",
        "--filter-smaller-size",
        "1024",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_delete_marker_only_allows_mtime_and_key_regex_filters() {
    // Modification-time and key-regex filters still apply to delete markers, so
    // they must NOT conflict with --filter-delete-marker-only.
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-delete-marker-only",
        "--delete-all-versions",
        "--filter-mtime-before",
        "2023-01-01T00:00:00Z",
        "--filter-include-regex",
        r"\.log$",
    ];
    let cli = parse_from_args(args).expect("mtime/key-regex filters should be allowed");
    let config = Config::try_from(cli).unwrap();
    assert!(config.filter_config.delete_marker_only);
    assert!(config.filter_config.before_time.is_some());
    assert!(config.filter_config.include_regex.is_some());
}

#[test]
fn config_keep_latest_only_wired_to_filter_config() {
    init_dummy_tracing_subscriber();

    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--keep-latest-only",
        "--delete-all-versions",
    ];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert!(config.filter_config.keep_latest_only);
}

#[test]
fn config_keep_latest_only_defaults_to_false() {
    init_dummy_tracing_subscriber();

    let args = vec!["s3rm", "s3://bucket/"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert!(!config.filter_config.keep_latest_only);
}

#[test]
fn parse_if_match_conflicts_with_delete_all_versions() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--if-match",
        "--delete-all-versions",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn parse_if_match_conflicts_with_keep_latest_only_via_delete_all_versions() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--if-match",
        "--keep-latest-only",
        "--delete-all-versions",
    ];
    assert!(parse_from_args(args).is_err());
}

#[test]
fn config_from_full_args_with_if_match() {
    init_dummy_tracing_subscriber();

    let args = vec![
        "s3rm",
        "s3://bucket/prefix/",
        "--dry-run",
        "--batch-size",
        "500",
        "--worker-size",
        "50",
        "--if-match",
        "--max-delete",
        "10000",
        "--filter-include-regex",
        ".*\\.log$",
    ];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();

    assert!(config.dry_run);
    assert!(!config.force);
    assert_eq!(config.batch_size, 500);
    assert_eq!(config.worker_size, 50);
    assert!(config.if_match);
    assert!(!config.delete_all_versions);
    assert_eq!(config.max_delete, Some(10000));
    assert!(config.filter_config.include_regex.is_some());
}

// ---------------------------------------------------------------------------
// build_filter_config tests — exercises the expect() paths
// ---------------------------------------------------------------------------

#[test]
fn build_filter_config_compiles_include_regex() {
    let args = vec!["s3rm", "s3://bucket/", "--filter-include-regex", r"\.csv$"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    let regex = config.filter_config.include_regex.unwrap();
    assert!(regex.is_match("file.csv").unwrap());
    assert!(!regex.is_match("file.txt").unwrap());
}

#[test]
fn build_filter_config_compiles_exclude_regex() {
    let args = vec!["s3rm", "s3://bucket/", "--filter-exclude-regex", r"^temp/"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    let regex = config.filter_config.exclude_regex.unwrap();
    assert!(regex.is_match("temp/file.txt").unwrap());
    assert!(!regex.is_match("data/file.txt").unwrap());
}

#[test]
fn build_filter_config_compiles_content_type_regexes() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-include-content-type-regex",
        "text/.*",
        "--filter-exclude-content-type-regex",
        "text/html",
    ];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert!(config.filter_config.include_content_type_regex.is_some());
    assert!(config.filter_config.exclude_content_type_regex.is_some());
}

#[test]
fn build_filter_config_compiles_metadata_regexes() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-include-metadata-regex",
        "key=val",
        "--filter-exclude-metadata-regex",
        "secret=.*",
    ];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert!(config.filter_config.include_metadata_regex.is_some());
    assert!(config.filter_config.exclude_metadata_regex.is_some());
}

#[test]
fn build_filter_config_compiles_tag_regexes() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-include-tag-regex",
        "env=prod",
        "--filter-exclude-tag-regex",
        "env=dev",
    ];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert!(config.filter_config.include_tag_regex.is_some());
    assert!(config.filter_config.exclude_tag_regex.is_some());
}

#[test]
fn build_filter_config_no_filters_all_none() {
    let args = vec!["s3rm", "s3://bucket/"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert!(config.filter_config.include_regex.is_none());
    assert!(config.filter_config.exclude_regex.is_none());
    assert!(config.filter_config.larger_size.is_none());
    assert!(config.filter_config.smaller_size.is_none());
    assert!(config.filter_config.before_time.is_none());
    assert!(config.filter_config.after_time.is_none());
}

#[test]
fn build_filter_config_mtime_before() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-mtime-before",
        "2024-06-01T00:00:00Z",
    ];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert!(config.filter_config.before_time.is_some());
}

#[test]
fn build_filter_config_mtime_after() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-mtime-after",
        "2024-01-01T00:00:00Z",
    ];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert!(config.filter_config.after_time.is_some());
}

#[test]
fn build_filter_config_size_zero() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-larger-size",
        "0",
        "--filter-smaller-size",
        "1",
    ];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert_eq!(config.filter_config.larger_size, Some(0));
    assert_eq!(config.filter_config.smaller_size, Some(1));
}

#[test]
fn build_filter_config_size_values_are_u64() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-larger-size",
        "1GiB",
        "--filter-smaller-size",
        "2GiB",
    ];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert_eq!(config.filter_config.larger_size, Some(1024 * 1024 * 1024));
    assert_eq!(
        config.filter_config.smaller_size,
        Some(2 * 1024 * 1024 * 1024)
    );
}

#[test]
fn build_filter_config_larger_size_only() {
    let args = vec!["s3rm", "s3://bucket/", "--filter-larger-size", "500"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert_eq!(config.filter_config.larger_size, Some(500));
    assert!(config.filter_config.smaller_size.is_none());
}

#[test]
fn build_filter_config_smaller_size_only() {
    let args = vec!["s3rm", "s3://bucket/", "--filter-smaller-size", "500"];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert!(config.filter_config.larger_size.is_none());
    assert_eq!(config.filter_config.smaller_size, Some(500));
}

#[test]
fn build_filter_config_size_with_human_units() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-larger-size",
        "512KiB",
        "--filter-smaller-size",
        "64MiB",
    ];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert_eq!(config.filter_config.larger_size, Some(512 * 1024));
    assert_eq!(config.filter_config.smaller_size, Some(64 * 1024 * 1024));
}

#[test]
fn build_filter_config_mtime_normalizes_offset_to_utc() {
    let args = vec![
        "s3rm",
        "s3://bucket/",
        "--filter-mtime-before",
        "2024-06-01T09:00:00+09:00",
        "--filter-mtime-after",
        "2024-01-01 00:00:00.123Z",
    ];
    let cli = parse_from_args(args).unwrap();
    let config = Config::try_from(cli).unwrap();
    let before = config.filter_config.before_time.unwrap();
    let after = config.filter_config.after_time.unwrap();
    assert_eq!(before.offset(), time::UtcOffset::UTC);
    assert_eq!(before.unix_timestamp(), 1_717_200_000);
    assert_eq!(after.unix_timestamp_nanos(), 1_704_067_200_123_000_000);
}

#[test]
fn parse_filter_mtime_rejects_invalid_values() {
    for value in [
        "2024-06-01",
        "2024-06-01T00:00:00",
        "2024-06-01X00:00:00Z",
        "not a date",
    ] {
        let args = vec!["s3rm", "s3://bucket/", "--filter-mtime-before", value];
        assert!(parse_from_args(args).is_err(), "accepted {value}");
        let args = vec!["s3rm", "s3://bucket/", "--filter-mtime-after", value];
        assert!(parse_from_args(args).is_err(), "accepted {value}");
    }
}

// ---------------------------------------------------------------------------
// Config::try_from re-validation of values that bypassed the clap parsers
// ---------------------------------------------------------------------------
//
// clap's value parsers normally reject these at parse time. `CLIArgs` fields
// are public, though, so a library user can build or mutate one directly;
// `Config::try_from` must still reject the bad value instead of panicking.

#[test]
fn config_rejects_invalid_filter_larger_size_set_after_parsing() {
    init_dummy_tracing_subscriber();

    let mut cli = parse_from_args(vec!["s3rm", "s3://bucket/"]).unwrap();
    cli.filter_larger_size = Some("not-a-size".to_string());

    let err = Config::try_from(cli).err().unwrap();
    assert!(
        err.starts_with("Invalid filter-larger-size:"),
        "unexpected error: {err}"
    );
}

#[test]
fn config_rejects_invalid_filter_smaller_size_set_after_parsing() {
    init_dummy_tracing_subscriber();

    let mut cli = parse_from_args(vec!["s3rm", "s3://bucket/"]).unwrap();
    cli.filter_smaller_size = Some("not-a-size".to_string());

    let err = Config::try_from(cli).err().unwrap();
    assert!(
        err.starts_with("Invalid filter-smaller-size:"),
        "unexpected error: {err}"
    );
}

#[cfg(feature = "lua_support")]
#[test]
fn config_rejects_invalid_lua_vm_memory_limit_set_after_parsing() {
    init_dummy_tracing_subscriber();

    let mut cli = parse_from_args(vec!["s3rm", "s3://bucket/"]).unwrap();
    cli.lua_vm_memory_limit = "not-a-size".to_string();

    let err = Config::try_from(cli).err().unwrap();
    assert!(
        err.starts_with("Invalid lua-vm-memory-limit:"),
        "unexpected error: {err}"
    );
}

#[test]
fn config_target_request_payer_sets_requester() {
    init_dummy_tracing_subscriber();

    let cli = parse_from_args(vec!["s3rm", "s3://bucket/", "--target-request-payer"]).unwrap();
    let config = Config::try_from(cli).unwrap();
    let client_config = config.target_client_config.unwrap();
    assert_eq!(
        client_config.request_payer,
        Some(aws_sdk_s3::types::RequestPayer::Requester)
    );

    let cli = parse_from_args(vec!["s3rm", "s3://bucket/"]).unwrap();
    let config = Config::try_from(cli).unwrap();
    assert_eq!(config.target_client_config.unwrap().request_payer, None);
}

// ---------------------------------------------------------------------------
// Lua callback scripts: registration and compile failures
// ---------------------------------------------------------------------------

#[cfg(feature = "lua_support")]
fn write_temp_lua_script(source: &str) -> tempfile::NamedTempFile {
    use std::io::Write;

    let mut file = tempfile::Builder::new().suffix(".lua").tempfile().unwrap();
    file.write_all(source.as_bytes()).unwrap();
    file.flush().unwrap();
    file
}

#[cfg(feature = "lua_support")]
#[test]
fn config_registers_lua_filter_and_event_callbacks() {
    init_dummy_tracing_subscriber();

    let cli = parse_from_args(vec![
        "s3rm",
        "s3://bucket/",
        "--filter-callback-lua-script",
        "examples/filter.lua",
        "--event-callback-lua-script",
        "examples/event.lua",
    ])
    .unwrap();
    let config = Config::try_from(cli).unwrap();

    assert_eq!(
        config.filter_callback_lua_script.as_deref(),
        Some("examples/filter.lua")
    );
    assert_eq!(
        config.event_callback_lua_script.as_deref(),
        Some("examples/event.lua")
    );
    assert!(config.filter_manager.is_callback_registered());
    assert!(config.event_manager.is_callback_registered());
}

#[cfg(feature = "lua_support")]
#[test]
fn config_without_lua_scripts_registers_no_callbacks() {
    init_dummy_tracing_subscriber();

    let cli = parse_from_args(vec!["s3rm", "s3://bucket/"]).unwrap();
    let config = Config::try_from(cli).unwrap();

    assert!(!config.filter_manager.is_callback_registered());
    assert!(!config.event_manager.is_callback_registered());
}

#[cfg(feature = "lua_support")]
#[test]
fn config_rejects_filter_lua_script_that_does_not_compile() {
    init_dummy_tracing_subscriber();

    let script = write_temp_lua_script("function filter(object) return true -- missing end");
    let cli = parse_from_args(vec![
        "s3rm",
        "s3://bucket/",
        "--filter-callback-lua-script",
        script.path().to_str().unwrap(),
    ])
    .unwrap();

    let err = Config::try_from(cli).err().unwrap();
    assert!(
        err.starts_with("Failed to load filter Lua script:"),
        "unexpected error: {err}"
    );
}

#[cfg(feature = "lua_support")]
#[test]
fn config_rejects_event_lua_script_that_does_not_compile() {
    init_dummy_tracing_subscriber();

    let script = write_temp_lua_script("function on_event(event) -- missing end");
    let cli = parse_from_args(vec![
        "s3rm",
        "s3://bucket/",
        "--event-callback-lua-script",
        script.path().to_str().unwrap(),
    ])
    .unwrap();

    let err = Config::try_from(cli).err().unwrap();
    assert!(
        err.starts_with("Failed to load event Lua script:"),
        "unexpected error: {err}"
    );
}

// Only the options for connecting to the storage, performance, logging, retry and timeout are read
// from the environment. The others decide what is deleted, so a variable set for an unrelated
// purpose must not silently change them.
#[test]
fn only_options_of_allowed_categories_are_read_from_env() {
    use clap::CommandFactory;

    const ENV_CATEGORIES: [&str; 5] = [
        "AWS Configuration",
        "Performance",
        "Tracing/Logging",
        "Retry Options",
        "Timeout Options",
    ];
    // The variable name BATCH_SIZE is too generic. AWS_CONFIG_FILE and AWS_SHARED_CREDENTIALS_FILE
    // are read by the SDK itself, which expands `~` and ignores a missing file.
    // AWS_MAX_ATTEMPTS is a standard AWS SDK variable that is often set for other tools. The verbosity flags
    // (-v/-q) have never been read from the environment.
    const NO_ENV_OPTIONS: [&str; 6] = [
        "batch_size",
        "aws_config_file",
        "aws_shared_credentials_file",
        "aws_max_attempts",
        "verbose",
        "quiet",
    ];

    for arg in CLIArgs::command().get_arguments() {
        let name = arg.get_id().as_str();
        let expected = arg
            .get_help_heading()
            .is_some_and(|heading| ENV_CATEGORIES.contains(&heading))
            && !NO_ENV_OPTIONS.contains(&name);
        assert_eq!(
            arg.get_env().is_some(),
            expected,
            "unexpected environment variable support of option {name}"
        );
    }
}

#[test]
fn check_s3_target_express_onezone_access_point_arn() {
    for target in [
        "s3://arn:aws:s3express:us-east-1:111111111111:accesspoint/name--use1-az4--xa-s3",
        "s3://arn:aws:s3express:us-east-1:111111111111:accesspoint/name--use1-az4--xa-s3/",
        "s3://arn:aws:s3express:us-east-1:111111111111:accesspoint/name--use1-az4--xa-s3/a?b#c",
        "s3://arn:aws-cn:s3express:cn-north-1:111111111111:accesspoint/name--cnn1-az1--xa-s3/key",
    ] {
        assert_eq!(check_s3_target(target).unwrap(), target, "target: {target}");
    }

    for target in [
        // Not an access point for directory buckets (the name does not end with "--xa-s3").
        "s3://arn:aws:s3express:us-east-1:111111111111:accesspoint/name",
        "s3://arn:aws:s3express:us-east-1:111111111111:accesspoint/name--use1-az4--x-s3",
        "s3://arn:aws:s3express:us-east-1:111111111111:bucket/name--use1-az4--xa-s3",
        "s3://arn:aws:s3express",
        // '?' and '#' are not valid in an access point name.
        "s3://arn:aws:s3express:us-east-1:111111111111:accesspoint/na?me--xa-s3/key",
        "s3://arn:aws:s3express:us-east-1:111111111111:accesspoint/na#me--xa-s3",
        // ... nor in the region or the account ID.
        "s3://arn:aws:s3express:us-ea?st-1:111111111111:accesspoint/name--use1-az4--xa-s3/dir/",
        "s3://arn:aws:s3express:us-east-1:not#an-account:accesspoint/name--use1-az4--xa-s3/dir/",
        "s3://arn:aws:s3express:us-ea?st-1:not#an-account:accesspoint/name--use1-az4--xa-s3/dir/",
        // The account ID is not 12 digits.
        "s3://arn:aws:s3express:us-east-1:1234:accesspoint/name--use1-az4--xa-s3",
    ] {
        assert_eq!(
            check_s3_target(target).unwrap_err(),
            ERROR_MESSAGE_INVALID_TARGET,
            "target: {target}"
        );
    }
}

#[test]
fn config_from_express_onezone_access_point_arn_target() {
    init_dummy_tracing_subscriber();

    let cli = parse_from_args(vec![
        "s3rm",
        "s3://arn:aws:s3express:us-east-1:111111111111:accesspoint/name--use1-az4--xa-s3/dir/key",
    ])
    .unwrap();
    let config = Config::try_from(cli).unwrap();

    // The access point name is used as the bucket, and it is handled as Express One Zone.
    let StoragePath::S3 { bucket, prefix } = config.target;
    assert_eq!(bucket, "name--use1-az4--xa-s3");
    assert_eq!(prefix, "dir/key");
    assert_eq!(config.batch_size, 1);

    // parse_target also rejects an invalid s3express ARN when the value parser is bypassed.
    let mut cli = parse_from_args(vec!["s3rm", "s3://my-bucket/prefix"]).unwrap();
    cli.target = "s3://arn:aws:s3express:us-east-1:111111111111:accesspoint/name".to_string();
    assert_eq!(
        Config::try_from(cli).unwrap_err(),
        ERROR_MESSAGE_INVALID_TARGET
    );
}

#[test]
fn removed_env_vars_that_limited_deletion_are_rejected() {
    use clap::CommandFactory;

    let args = parse_from_args(["s3rm", "s3://bucket/"]).unwrap();

    // Every filter is covered, including one added later.
    let command = CLIArgs::command();
    let options = command.get_arguments().filter_map(|arg| arg.get_long());
    let limits: Vec<_> = options
        .filter(|name| {
            name.starts_with("filter-")
                || [
                    "max-delete",
                    "keep-latest-only",
                    "dry-run",
                    "if-match",
                    "warn-as-error",
                ]
                .contains(name)
        })
        .collect();
    assert!(limits.len() >= 18);
    for option in limits {
        let variable = option.to_ascii_uppercase().replace('-', "_");
        let error = args
            .check_removed_env_vars(|name| (name == variable).then(|| "true".into()))
            .unwrap_err();
        assert!(error.contains(&variable), "{error}");
        assert!(error.contains(&format!("--{option} ")), "{error}");
    }
}

#[test]
fn removed_env_vars_without_effect_are_accepted() {
    let args = parse_from_args(["s3rm", "s3://bucket/"]).unwrap();
    assert!(args.check_removed_env_vars(|_| None).is_ok());
    assert!(args.check_removed_env_vars(|_| Some("".into())).is_ok());
    for value in ["false", "FALSE", "0", "off"] {
        assert!(
            args.check_removed_env_vars(|name| (name == "KEEP_LATEST_ONLY").then(|| value.into()))
                .is_ok()
        );
    }
    // Not a flag: `0` is a value.
    assert!(
        args.check_removed_env_vars(|name| (name == "FILTER_LARGER_SIZE").then(|| "0".into()))
            .is_err()
    );
    // A standard AWS SDK variable that does not change what is deleted.
    assert!(
        args.check_removed_env_vars(|name| (name == "AWS_MAX_ATTEMPTS").then(|| "3".into()))
            .is_ok()
    );
    // It widened the deletion, so ignoring it is safe.
    assert!(
        args.check_removed_env_vars(|name| (name == "DELETE_ALL_VERSIONS").then(|| "true".into()))
            .is_ok()
    );

    // The option on the command line takes precedence over the variable, as before.
    let args = parse_from_args(["s3rm", "--max-delete", "5", "s3://bucket/"]).unwrap();
    assert!(
        args.check_removed_env_vars(|name| (name == "MAX_DELETE").then(|| "10".into()))
            .is_ok()
    );
    for (option, variable) in [
        ("--dry-run", "DRY_RUN"),
        ("--if-match", "IF_MATCH"),
        ("--warn-as-error", "WARN_AS_ERROR"),
    ] {
        let args = parse_from_args(["s3rm", option, "s3://bucket/"]).unwrap();
        assert!(
            args.check_removed_env_vars(|name| (name == variable).then(|| "true".into()))
                .is_ok()
        );
    }
}
