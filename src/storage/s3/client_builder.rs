use aws_config::meta::region::{ProvideRegion, RegionProviderChain};
use aws_config::retry::RetryConfig;
use aws_config::{BehaviorVersion, ConfigLoader};
use aws_runtime::env_config::file::{EnvConfigFileKind, EnvConfigFiles};
use aws_runtime::fs_util::{Os, home_dir};
use aws_sdk_s3::Client;
use aws_sdk_s3::config::Builder;
use std::borrow::Cow;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, anyhow};
use tracing::warn;

use crate::config::ClientConfig;
use crate::types::error::S3rmError;
use aws_smithy_runtime_api::client::stalled_stream_protection::StalledStreamProtectionConfig;
use aws_smithy_types::timeout::TimeoutConfig;
use aws_types::SdkConfig;
use aws_types::os_shim_internal::{Env, Fs};
use aws_types::region::Region;

impl ClientConfig {
    pub async fn create_client(&self) -> Client {
        self.build_client(None).await
    }

    /// Creates the S3 client used for `bucket`.
    ///
    /// Unlike `create_client()`, `s3.addressing_style = path` in the profile is not applied to
    /// a bucket given as an ARN, which the SDK rejects with path-style addressing.
    pub(crate) async fn create_client_for_bucket(&self, bucket: &str) -> Client {
        self.build_client(Some(bucket)).await
    }

    async fn build_client(&self, bucket: Option<&str>) -> Client {
        let mut config_builder = Builder::from(&self.load_sdk_config().await)
            .force_path_style(self.resolve_force_path_style(bucket).await)
            .request_checksum_calculation(self.request_checksum_calculation)
            .accelerate(self.accelerate);

        if let Some(timeout_config) = self.build_timeout_config() {
            config_builder = config_builder.timeout_config(timeout_config);
        }

        Client::from_conf(config_builder.build())
    }

    /// Returns true if path-style addressing is requested by `force_path_style` of this config
    /// or by `s3.addressing_style = path` in the profile.
    ///
    /// The SDK does not read `addressing_style` by itself, so the profile the SDK config is
    /// loaded from (the specified one, otherwise `AWS_PROFILE` or `default`) is read here.
    ///
    /// The profile setting is a preference shared by every command that uses the profile, so
    /// it is ignored where the SDK rejects path-style addressing: with Transfer Acceleration
    /// and with a bucket given as an ARN. `force_path_style` is explicit and is kept as is.
    async fn resolve_force_path_style(&self, bucket: Option<&str>) -> bool {
        if self.force_path_style {
            return true;
        }

        if self.accelerate || bucket.is_some_and(is_arn_bucket) {
            return false;
        }

        let profile_name = match &self.credential {
            crate::types::S3Credentials::Profile(profile_name) => {
                Some(Cow::Owned(profile_name.clone()))
            }
            _ => None,
        };
        // Read the same files as the SDK config, so that the addressing style does not come
        // from a different file than the endpoint URL and the region.
        let profile_files = self.build_profile_files().unwrap_or_default();

        // An unreadable or invalid config file is reported by the SDK when it matters.
        let Ok(profile_set) =
            aws_config::profile::load(&Fs::real(), &Env::real(), &profile_files, profile_name)
                .await
        else {
            return false;
        };

        profile_set
            .get("s3")
            .and_then(parse_s3_addressing_style)
            .is_some_and(|addressing_style| addressing_style.eq_ignore_ascii_case("path"))
    }

    /// Checks that the AWS config files this config refers to can take effect.
    ///
    /// The SDK treats a file it cannot load and a profile it cannot find as empty settings, and
    /// only logs a warning that is hidden by default. The endpoint URL in the file would then be
    /// lost, and objects would be deleted from a different storage than intended.
    ///
    /// Returns an error if a custom file cannot be loaded or does not define the selected
    /// profile. For a file given by `AWS_CONFIG_FILE` / `AWS_SHARED_CREDENTIALS_FILE`, only a
    /// warning is logged, because ignoring a missing file is the behavior of the SDK and the
    /// AWS CLI.
    pub(crate) async fn check_profile_files(&self) -> Result<()> {
        for message in self
            .check_profile_files_with(&Fs::real(), &Env::real())
            .await?
        {
            warn!("{message}");
        }
        Ok(())
    }

    // Returns the warnings.
    async fn check_profile_files_with(&self, fs: &Fs, env: &Env) -> Result<Vec<String>> {
        let location = &self.client_config_location;

        let mut warnings = Vec::new();
        for (custom_file, env_name) in [
            (&location.aws_config_file, "AWS_CONFIG_FILE"),
            (
                &location.aws_shared_credentials_file,
                "AWS_SHARED_CREDENTIALS_FILE",
            ),
        ] {
            // The SDK does not read the variable if the custom file is specified.
            if custom_file.is_some() {
                continue;
            }
            if let Ok(path) = env.get(env_name) {
                if let Err(e) = fs.read_to_end(expand_home(&path, env)).await {
                    warnings.push(format!(
                        "The file specified by {env_name} is ignored because it cannot be read: {path}: {e}"
                    ));
                }
            }
        }

        let Some(profile_files) = self.build_profile_files() else {
            return Ok(warnings);
        };

        let target_profile = match &self.credential {
            crate::types::S3Credentials::Profile(profile_name) => Some(profile_name.clone()),
            _ => None,
        };
        let profile_set = load_profile_set(fs, env, &profile_files, target_profile.clone()).await?;
        let selected_profile = profile_set.selected_profile();

        // As with the AWS CLI, `default` does not have to be defined.
        if selected_profile == "default" {
            return Ok(warnings);
        }

        if profile_set.get_profile(selected_profile).is_none() {
            return Err(anyhow!(S3rmError::InvalidConfig(format!(
                "The profile `{selected_profile}` is not defined in the AWS config files."
            ))));
        }

        // A profile from AWS_PROFILE may be meant for the default files and be defined only in
        // `~/.aws/credentials`. The custom config file would then have no effect.
        if let (None, Some(path)) = (&target_profile, &location.aws_config_file) {
            let config_file = EnvConfigFiles::builder()
                .with_file(EnvConfigFileKind::Config, path)
                .build();
            let config_profile_set = load_profile_set(fs, env, &config_file, None).await?;
            if config_profile_set.get_profile(selected_profile).is_none() {
                return Err(anyhow!(S3rmError::InvalidConfig(format!(
                    "The profile `{selected_profile}` selected by AWS_PROFILE is not defined in --aws-config-file: {}. \
                     Specify the profile with --target-profile, or unset AWS_PROFILE.",
                    path.display()
                ))));
            }
        }

        Ok(warnings)
    }

    async fn load_sdk_config(&self) -> SdkConfig {
        self.build_sdk_config_loader().load().await
    }

    fn build_sdk_config_loader(&self) -> ConfigLoader {
        let config_loader = if self.disable_stalled_stream_protection {
            aws_config::defaults(BehaviorVersion::latest())
                .stalled_stream_protection(StalledStreamProtectionConfig::disabled())
        } else {
            aws_config::defaults(BehaviorVersion::latest())
                .stalled_stream_protection(StalledStreamProtectionConfig::enabled().build())
        };
        let mut config_loader = self
            .load_config_credential(config_loader)
            .retry_config(self.build_retry_config());

        if let Some(region_provider) = self.build_region_provider() {
            config_loader = config_loader.region(region_provider);
        }

        // Select the profile for the whole SDK config, not only for the credentials and the
        // region. Otherwise the remaining profile settings, such as `endpoint_url` in the
        // `[services ...]` section the profile refers to, are read from the default profile.
        if let crate::types::S3Credentials::Profile(profile_name) = &self.credential {
            config_loader = config_loader.profile_name(profile_name);
        }

        // The custom file locations apply with every credential, as AWS_CONFIG_FILE and
        // AWS_SHARED_CREDENTIALS_FILE do. Without a profile, the SDK selects the profile in them
        // as in its default files (AWS_PROFILE, otherwise `default`).
        if let Some(profile_files) = self.build_profile_files() {
            config_loader = config_loader.profile_files(profile_files);
        }

        if let Some(endpoint_url) = &self.endpoint_url {
            config_loader = config_loader.endpoint_url(endpoint_url);
        };

        config_loader
    }

    fn load_config_credential(&self, mut config_loader: ConfigLoader) -> ConfigLoader {
        match &self.credential {
            crate::types::S3Credentials::Credentials { access_keys } => {
                let credentials = aws_sdk_s3::config::Credentials::new(
                    access_keys.access_key.to_string(),
                    access_keys.secret_access_key.to_string(),
                    access_keys.session_token.clone(),
                    None,
                    "",
                );
                config_loader = config_loader.credentials_provider(credentials);
            }
            crate::types::S3Credentials::Profile(profile_name) => {
                let mut builder = aws_config::profile::ProfileFileCredentialsProvider::builder();

                if let Some(profile_files) = self.build_profile_files() {
                    builder = builder.profile_files(profile_files);
                }

                config_loader =
                    config_loader.credentials_provider(builder.profile_name(profile_name).build());
            }
            crate::types::S3Credentials::FromEnvironment => {}
        }
        config_loader
    }

    // Returns None to let the SDK config resolve the region with the default chain of the SDK
    // (environment variables, the profile, IMDS). Unlike `or_default_provider()`, that chain reads
    // the profile files of the SDK config, so it honors the custom file locations.
    fn build_region_provider(&self) -> Option<Box<dyn ProvideRegion>> {
        if matches!(
            &self.credential,
            crate::types::S3Credentials::FromEnvironment
        ) {
            return self
                .region
                .clone()
                .map(|region| Box::new(Region::new(region)) as Box<dyn ProvideRegion>);
        }

        let mut builder = aws_config::profile::ProfileFileRegionProvider::builder();

        if let Some(profile_files) = self.build_profile_files() {
            builder = builder.profile_files(profile_files);
        }

        if let crate::types::S3Credentials::Profile(profile_name) = &self.credential {
            builder = builder.profile_name(profile_name)
        }

        Some(Box::new(
            RegionProviderChain::first_try(self.region.clone().map(Region::new))
                .or_else(builder.build()),
        ))
    }

    // Build a single EnvConfigFiles covering BOTH the config and credentials files, so
    // profile resolution sees the same set of files for the region, the credentials and the
    // SDK config. Custom paths are wired in for whichever flag the user supplied; the default
    // location is included for the other kind so that e.g. `--aws-config-file` does not
    // silently drop `~/.aws/credentials`.
    // Returns None when neither path is provided so the SDK uses its defaults.
    fn build_profile_files(&self) -> Option<EnvConfigFiles> {
        let aws_config_file = self.client_config_location.aws_config_file.as_ref();
        let aws_shared_credentials_file = self
            .client_config_location
            .aws_shared_credentials_file
            .as_ref();

        if aws_config_file.is_none() && aws_shared_credentials_file.is_none() {
            return None;
        }

        let mut builder = EnvConfigFiles::builder();

        match aws_config_file {
            Some(path) => builder = builder.with_file(EnvConfigFileKind::Config, path),
            None => builder = builder.include_default_config_file(true),
        }

        match aws_shared_credentials_file {
            Some(path) => builder = builder.with_file(EnvConfigFileKind::Credentials, path),
            None => builder = builder.include_default_credentials_file(true),
        }

        Some(builder.build())
    }

    fn build_retry_config(&self) -> RetryConfig {
        RetryConfig::standard()
            .with_max_attempts(self.retry_config.aws_max_attempts)
            .with_initial_backoff(std::time::Duration::from_millis(
                self.retry_config.initial_backoff_milliseconds,
            ))
    }

    fn build_timeout_config(&self) -> Option<TimeoutConfig> {
        let operation_timeout = self
            .cli_timeout_config
            .operation_timeout_milliseconds
            .map(Duration::from_millis);
        let operation_attempt_timeout = self
            .cli_timeout_config
            .operation_attempt_timeout_milliseconds
            .map(Duration::from_millis);
        let connect_timeout = self
            .cli_timeout_config
            .connect_timeout_milliseconds
            .map(Duration::from_millis);
        let read_timeout = self
            .cli_timeout_config
            .read_timeout_milliseconds
            .map(Duration::from_millis);

        if operation_timeout.is_none()
            && operation_attempt_timeout.is_none()
            && connect_timeout.is_none()
            && read_timeout.is_none()
        {
            return None;
        }

        let mut builder = TimeoutConfig::builder();

        builder = if let Some(operation_timeout) = operation_timeout {
            builder.operation_timeout(operation_timeout)
        } else {
            builder
        };

        builder = if let Some(operation_attempt_timeout) = operation_attempt_timeout {
            builder.operation_attempt_timeout(operation_attempt_timeout)
        } else {
            builder
        };

        builder = if let Some(connect_timeout) = connect_timeout {
            builder.connect_timeout(connect_timeout)
        } else {
            builder
        };

        builder = if let Some(read_timeout) = read_timeout {
            builder.read_timeout(read_timeout)
        } else {
            builder
        };

        Some(builder.build())
    }
}

async fn load_profile_set(
    fs: &Fs,
    env: &Env,
    profile_files: &EnvConfigFiles,
    profile_name: Option<String>,
) -> Result<aws_config::profile::ProfileSet> {
    aws_config::profile::load(fs, env, profile_files, profile_name.map(Cow::Owned))
        .await
        .map_err(|e| {
            anyhow!(S3rmError::InvalidConfig(format!(
                "Failed to load the AWS config files: {}",
                aws_smithy_types::error::display::DisplayErrorContext(&e)
            )))
        })
}

// Expands a leading `~` in the same way as the SDK does for AWS_CONFIG_FILE and
// AWS_SHARED_CREDENTIALS_FILE.
fn expand_home(path: &str, env: &Env) -> PathBuf {
    let path = Path::new(path);
    let mut components = path.components();
    match (components.next(), home_dir(env, Os::real())) {
        (Some(Component::Normal(first)), Some(home)) if first == "~" => {
            let mut expanded = PathBuf::from(home);
            expanded.extend(components);
            expanded
        }
        _ => path.into(),
    }
}

// Extracts `addressing_style` from the nested `s3` settings of a profile, which the SDK keeps
// as raw `key = value` lines.
fn parse_s3_addressing_style(s3_settings: &str) -> Option<&str> {
    s3_settings.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "addressing_style").then(|| value.trim())
    })
}

// Returns true if the bucket is given as an ARN, e.g. an access point.
fn is_arn_bucket(bucket: &str) -> bool {
    bucket.starts_with("arn:")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_utils::init_dummy_tracing_subscriber;
    use crate::types::{AccessKeys, ClientConfigLocation};
    use aws_sdk_s3::config::ProvideCredentials;
    use aws_smithy_types::checksum_config::RequestChecksumCalculation;

    #[tokio::test]
    async fn create_client_from_credentials() {
        init_dummy_tracing_subscriber();

        let client_config = ClientConfig {
            client_config_location: ClientConfigLocation {
                aws_config_file: None,
                aws_shared_credentials_file: None,
            },
            credential: crate::types::S3Credentials::Credentials {
                access_keys: AccessKeys {
                    access_key: "my_access_key".to_string(),
                    secret_access_key: "my_secret_access_key".to_string(),
                    session_token: Some("my_session_token".to_string()),
                },
            },
            region: Some("my-region".to_string()),
            endpoint_url: Some("https://my.endpoint.local".to_string()),
            force_path_style: false,
            retry_config: crate::config::RetryConfig {
                aws_max_attempts: 10,
                initial_backoff_milliseconds: 100,
            },
            cli_timeout_config: crate::config::CLITimeoutConfig {
                operation_timeout_milliseconds: None,
                operation_attempt_timeout_milliseconds: None,
                connect_timeout_milliseconds: None,
                read_timeout_milliseconds: None,
            },
            disable_stalled_stream_protection: false,
            request_checksum_calculation: RequestChecksumCalculation::WhenRequired,
            accelerate: false,
            request_payer: None,
        };

        let client = client_config.create_client().await;

        let retry_config = client.config().retry_config().unwrap();
        assert_eq!(retry_config.max_attempts(), 10);
        assert_eq!(
            retry_config.initial_backoff(),
            std::time::Duration::from_millis(100)
        );

        let timeout_config = client.config().timeout_config().unwrap();
        assert!(timeout_config.operation_timeout().is_none());
        assert!(timeout_config.operation_attempt_timeout().is_none());
        assert!(timeout_config.connect_timeout().is_some());
        assert!(timeout_config.read_timeout().is_none());
        assert!(timeout_config.has_timeouts());

        assert_eq!(
            client.config().region().unwrap().to_string(),
            "my-region".to_string()
        );
    }

    #[tokio::test]
    async fn create_client_from_credentials_with_custom_timeouts() {
        init_dummy_tracing_subscriber();

        let client_config = ClientConfig {
            client_config_location: ClientConfigLocation {
                aws_config_file: None,
                aws_shared_credentials_file: None,
            },
            credential: crate::types::S3Credentials::Credentials {
                access_keys: AccessKeys {
                    access_key: "my_access_key".to_string(),
                    secret_access_key: "my_secret_access_key".to_string(),
                    session_token: None,
                },
            },
            region: None,
            endpoint_url: Some("https://my.endpoint.local".to_string()),
            force_path_style: false,
            retry_config: crate::config::RetryConfig {
                aws_max_attempts: 5,
                initial_backoff_milliseconds: 200,
            },
            cli_timeout_config: crate::config::CLITimeoutConfig {
                operation_timeout_milliseconds: Some(1000),
                operation_attempt_timeout_milliseconds: Some(2000),
                connect_timeout_milliseconds: Some(3000),
                read_timeout_milliseconds: Some(4000),
            },
            disable_stalled_stream_protection: false,
            request_checksum_calculation: RequestChecksumCalculation::WhenRequired,
            accelerate: false,
            request_payer: None,
        };

        let client = client_config.create_client().await;

        let retry_config = client.config().retry_config().unwrap();
        assert_eq!(retry_config.max_attempts(), 5);
        assert_eq!(
            retry_config.initial_backoff(),
            std::time::Duration::from_millis(200)
        );

        let timeout_config = client.config().timeout_config().unwrap();
        assert_eq!(
            timeout_config.operation_timeout(),
            Some(Duration::from_millis(1000))
        );
        assert_eq!(
            timeout_config.operation_attempt_timeout(),
            Some(Duration::from_millis(2000))
        );
        assert_eq!(
            timeout_config.connect_timeout(),
            Some(Duration::from_millis(3000))
        );
        assert_eq!(
            timeout_config.read_timeout(),
            Some(Duration::from_millis(4000))
        );
        assert!(timeout_config.has_timeouts());
    }

    #[tokio::test]
    async fn create_client_from_credentials_with_default_region() {
        init_dummy_tracing_subscriber();

        let client_config = ClientConfig {
            client_config_location: ClientConfigLocation {
                aws_config_file: None,
                aws_shared_credentials_file: None,
            },
            credential: crate::types::S3Credentials::Credentials {
                access_keys: AccessKeys {
                    access_key: "my_access_key".to_string(),
                    secret_access_key: "my_secret_access_key".to_string(),
                    session_token: Some("my_session_token".to_string()),
                },
            },
            region: None,
            endpoint_url: Some("https://my.endpoint.local".to_string()),
            force_path_style: false,
            retry_config: crate::config::RetryConfig {
                aws_max_attempts: 10,
                initial_backoff_milliseconds: 100,
            },
            cli_timeout_config: crate::config::CLITimeoutConfig {
                operation_timeout_milliseconds: Some(1000),
                operation_attempt_timeout_milliseconds: Some(2000),
                connect_timeout_milliseconds: Some(3000),
                read_timeout_milliseconds: Some(4000),
            },
            disable_stalled_stream_protection: false,
            request_checksum_calculation: RequestChecksumCalculation::WhenRequired,
            accelerate: false,
            request_payer: None,
        };

        let client = client_config.create_client().await;

        let retry_config = client.config().retry_config().unwrap();
        assert_eq!(retry_config.max_attempts(), 10);
        assert_eq!(
            retry_config.initial_backoff(),
            std::time::Duration::from_millis(100)
        );

        let timeout_config = client.config().timeout_config().unwrap();
        assert_eq!(
            timeout_config.operation_timeout(),
            Some(Duration::from_millis(1000))
        );
        assert_eq!(
            timeout_config.operation_attempt_timeout(),
            Some(Duration::from_millis(2000))
        );
        assert_eq!(
            timeout_config.connect_timeout(),
            Some(Duration::from_millis(3000))
        );
        assert_eq!(
            timeout_config.read_timeout(),
            Some(Duration::from_millis(4000))
        );
        assert!(timeout_config.has_timeouts());
    }

    #[tokio::test]
    async fn create_client_from_custom_profile() {
        init_dummy_tracing_subscriber();

        let client_config = ClientConfig {
            client_config_location: ClientConfigLocation {
                aws_config_file: Some("./test_data/test_config/config".into()),
                aws_shared_credentials_file: Some("./test_data/test_config/credentials".into()),
            },
            credential: crate::types::S3Credentials::Profile("aws".to_string()),
            region: Some("my-region".to_string()),
            endpoint_url: Some("https://my.endpoint.local".to_string()),
            force_path_style: false,
            retry_config: crate::config::RetryConfig {
                aws_max_attempts: 10,
                initial_backoff_milliseconds: 100,
            },
            cli_timeout_config: crate::config::CLITimeoutConfig {
                operation_timeout_milliseconds: None,
                operation_attempt_timeout_milliseconds: None,
                connect_timeout_milliseconds: None,
                read_timeout_milliseconds: None,
            },
            disable_stalled_stream_protection: false,
            request_checksum_calculation: RequestChecksumCalculation::WhenRequired,
            accelerate: false,
            request_payer: None,
        };

        let client = client_config.create_client().await;

        let retry_config = client.config().retry_config().unwrap();
        assert_eq!(retry_config.max_attempts(), 10);
        assert_eq!(
            retry_config.initial_backoff(),
            std::time::Duration::from_millis(100)
        );

        assert_eq!(
            client.config().region().unwrap().to_string(),
            "my-region".to_string()
        );
    }

    #[tokio::test]
    async fn create_client_from_default_profile() {
        init_dummy_tracing_subscriber();

        let client_config = ClientConfig {
            client_config_location: ClientConfigLocation {
                aws_config_file: Some("./test_data/test_config/config".into()),
                aws_shared_credentials_file: Some("./test_data/test_config/credentials".into()),
            },
            credential: crate::types::S3Credentials::Profile("default".to_string()),
            region: None,
            endpoint_url: Some("https://my.endpoint.local".to_string()),
            force_path_style: false,
            retry_config: crate::config::RetryConfig {
                aws_max_attempts: 10,
                initial_backoff_milliseconds: 100,
            },
            cli_timeout_config: crate::config::CLITimeoutConfig {
                operation_timeout_milliseconds: None,
                operation_attempt_timeout_milliseconds: None,
                connect_timeout_milliseconds: None,
                read_timeout_milliseconds: None,
            },
            disable_stalled_stream_protection: false,
            request_checksum_calculation: RequestChecksumCalculation::WhenRequired,
            accelerate: false,
            request_payer: None,
        };

        let client = client_config.create_client().await;

        let retry_config = client.config().retry_config().unwrap();
        assert_eq!(retry_config.max_attempts(), 10);
        assert_eq!(
            retry_config.initial_backoff(),
            std::time::Duration::from_millis(100)
        );

        assert_eq!(
            client.config().region().unwrap().to_string(),
            "us-west-1".to_string()
        );
    }

    #[tokio::test]
    async fn create_client_from_custom_profile_overriding_region() {
        init_dummy_tracing_subscriber();

        let client_config = ClientConfig {
            client_config_location: ClientConfigLocation {
                aws_config_file: Some("./test_data/test_config/config".into()),
                aws_shared_credentials_file: Some("./test_data/test_config/credentials".into()),
            },
            credential: crate::types::S3Credentials::Profile("aws".to_string()),
            region: Some("my-region2".to_string()),
            endpoint_url: Some("https://my.endpoint.local".to_string()),
            force_path_style: false,
            retry_config: crate::config::RetryConfig {
                aws_max_attempts: 10,
                initial_backoff_milliseconds: 100,
            },
            cli_timeout_config: crate::config::CLITimeoutConfig {
                operation_timeout_milliseconds: None,
                operation_attempt_timeout_milliseconds: None,
                connect_timeout_milliseconds: None,
                read_timeout_milliseconds: None,
            },
            disable_stalled_stream_protection: false,
            request_checksum_calculation: RequestChecksumCalculation::WhenRequired,
            accelerate: false,
            request_payer: None,
        };

        let client = client_config.create_client().await;

        let retry_config = client.config().retry_config().unwrap();
        assert_eq!(retry_config.max_attempts(), 10);
        assert_eq!(
            retry_config.initial_backoff(),
            std::time::Duration::from_millis(100)
        );

        assert_eq!(
            client.config().region().unwrap().to_string(),
            "my-region2".to_string()
        );
    }

    #[tokio::test]
    async fn create_client_from_custom_timeout_connect_only() {
        init_dummy_tracing_subscriber();

        let client_config = ClientConfig {
            client_config_location: ClientConfigLocation {
                aws_config_file: Some("./test_data/test_config/config".into()),
                aws_shared_credentials_file: Some("./test_data/test_config/credentials".into()),
            },
            credential: crate::types::S3Credentials::Profile("aws".to_string()),
            region: Some("my-region".to_string()),
            endpoint_url: Some("https://my.endpoint.local".to_string()),
            force_path_style: false,
            retry_config: crate::config::RetryConfig {
                aws_max_attempts: 10,
                initial_backoff_milliseconds: 100,
            },
            cli_timeout_config: crate::config::CLITimeoutConfig {
                operation_timeout_milliseconds: None,
                operation_attempt_timeout_milliseconds: None,
                connect_timeout_milliseconds: Some(1000),
                read_timeout_milliseconds: None,
            },
            disable_stalled_stream_protection: false,
            request_checksum_calculation: RequestChecksumCalculation::WhenRequired,
            accelerate: false,
            request_payer: None,
        };

        let client = client_config.create_client().await;

        let timeout_config = client.config().timeout_config().unwrap();
        assert!(timeout_config.operation_timeout().is_none());
        assert!(timeout_config.operation_attempt_timeout().is_none());
        assert_eq!(
            timeout_config.connect_timeout(),
            Some(Duration::from_millis(1000))
        );
        assert!(timeout_config.read_timeout().is_none());
        assert!(timeout_config.has_timeouts());
    }

    #[tokio::test]
    async fn create_client_from_custom_timeout_operation_only() {
        init_dummy_tracing_subscriber();

        let client_config = ClientConfig {
            client_config_location: ClientConfigLocation {
                aws_config_file: Some("./test_data/test_config/config".into()),
                aws_shared_credentials_file: Some("./test_data/test_config/credentials".into()),
            },
            credential: crate::types::S3Credentials::Profile("aws".to_string()),
            region: Some("my-region".to_string()),
            endpoint_url: Some("https://my.endpoint.local".to_string()),
            force_path_style: false,
            retry_config: crate::config::RetryConfig {
                aws_max_attempts: 10,
                initial_backoff_milliseconds: 100,
            },
            cli_timeout_config: crate::config::CLITimeoutConfig {
                operation_timeout_milliseconds: Some(1000),
                operation_attempt_timeout_milliseconds: None,
                connect_timeout_milliseconds: None,
                read_timeout_milliseconds: None,
            },
            disable_stalled_stream_protection: false,
            request_checksum_calculation: RequestChecksumCalculation::WhenRequired,
            accelerate: false,
            request_payer: None,
        };

        let client = client_config.create_client().await;

        let timeout_config = client.config().timeout_config().unwrap();
        assert_eq!(
            timeout_config.operation_timeout(),
            Some(Duration::from_millis(1000))
        );
        assert!(timeout_config.operation_attempt_timeout().is_none());
        assert!(timeout_config.connect_timeout().is_some());
        assert!(timeout_config.read_timeout().is_none());
        assert!(timeout_config.has_timeouts());
    }

    // ===================================================================
    // Profile file wiring tests — verify that both aws_config_file and
    // aws_shared_credentials_file are passed to both the credentials
    // provider and the region provider.
    // ===================================================================

    /// Helper: build a profile-based ClientConfig with the given file paths.
    fn profile_client_config(
        aws_config_file: Option<&str>,
        aws_shared_credentials_file: Option<&str>,
        profile_name: &str,
        region: Option<&str>,
    ) -> ClientConfig {
        ClientConfig {
            client_config_location: ClientConfigLocation {
                aws_config_file: aws_config_file.map(Into::into),
                aws_shared_credentials_file: aws_shared_credentials_file.map(Into::into),
            },
            credential: crate::types::S3Credentials::Profile(profile_name.to_string()),
            region: region.map(|r| r.to_string()),
            endpoint_url: Some("https://localhost".to_string()),
            force_path_style: false,
            retry_config: crate::config::RetryConfig {
                aws_max_attempts: 1,
                initial_backoff_milliseconds: 100,
            },
            cli_timeout_config: crate::config::CLITimeoutConfig {
                operation_timeout_milliseconds: None,
                operation_attempt_timeout_milliseconds: None,
                connect_timeout_milliseconds: None,
                read_timeout_milliseconds: None,
            },
            disable_stalled_stream_protection: false,
            request_checksum_calculation: RequestChecksumCalculation::WhenRequired,
            accelerate: false,
            request_payer: None,
        }
    }

    /// Both files provided — credentials resolve from credentials file.
    #[tokio::test]
    async fn profile_credentials_resolved_with_both_files() {
        init_dummy_tracing_subscriber();

        let config = profile_client_config(
            Some("./test_data/test_config/config"),
            Some("./test_data/test_config/credentials"),
            "aws",
            None,
        );

        let sdk_config = config.load_sdk_config().await;
        let provider = sdk_config.credentials_provider().unwrap();
        let creds = provider.provide_credentials().await.unwrap();

        assert_eq!(creds.access_key_id(), "my_aws_profile_access_key");
        assert_eq!(
            creds.secret_access_key(),
            "my_aws_profile_secret_access_key"
        );
        assert_eq!(creds.session_token(), Some("my_aws_profile_session_token"));
    }

    /// Both files provided — region resolves from config file.
    #[tokio::test]
    async fn profile_region_resolved_with_both_files() {
        init_dummy_tracing_subscriber();

        let config = profile_client_config(
            Some("./test_data/test_config/config"),
            Some("./test_data/test_config/credentials"),
            "aws",
            None, // no CLI override — should fall back to config file
        );

        let sdk_config = config.load_sdk_config().await;

        assert_eq!(sdk_config.region().unwrap().to_string(), "ap-northeast-1");
    }

    /// Only credentials file — credentials resolve, region uses CLI value.
    #[tokio::test]
    async fn profile_credentials_resolved_with_credentials_file_only() {
        init_dummy_tracing_subscriber();

        let config = profile_client_config(
            None,
            Some("./test_data/test_config/credentials"),
            "aws",
            Some("us-east-1"),
        );

        let sdk_config = config.load_sdk_config().await;
        let provider = sdk_config.credentials_provider().unwrap();
        let creds = provider.provide_credentials().await.unwrap();

        assert_eq!(creds.access_key_id(), "my_aws_profile_access_key");
        assert_eq!(
            creds.secret_access_key(),
            "my_aws_profile_secret_access_key"
        );

        assert_eq!(sdk_config.region().unwrap().to_string(), "us-east-1");
    }

    /// Only config file — credentials defined in the config file are resolved.
    /// This is the primary scenario for the aws_config_file fix: profiles
    /// can define credentials in ~/.aws/config (e.g. for SSO, source_profile,
    /// or direct keys). Before the fix, the credentials provider never
    /// received the config file path, so these credentials would not resolve.
    #[tokio::test]
    async fn profile_credentials_resolved_from_config_file_only() {
        init_dummy_tracing_subscriber();

        let config = profile_client_config(
            Some("./test_data/test_config_creds_in_config/config"),
            None,
            "creds-in-config",
            None,
        );

        let sdk_config = config.load_sdk_config().await;
        let provider = sdk_config.credentials_provider().unwrap();
        let creds = provider.provide_credentials().await.unwrap();

        assert_eq!(creds.access_key_id(), "config_file_access_key");
        assert_eq!(creds.secret_access_key(), "config_file_secret_key");
    }

    /// Only config file — region resolves from config file.
    #[tokio::test]
    async fn profile_region_resolved_from_config_file_only() {
        init_dummy_tracing_subscriber();

        let config = profile_client_config(
            Some("./test_data/test_config_creds_in_config/config"),
            None,
            "creds-in-config",
            None,
        );

        let sdk_config = config.load_sdk_config().await;

        assert_eq!(sdk_config.region().unwrap().to_string(), "eu-central-1");
    }

    /// Both files, credentials in config file (not credentials file) —
    /// verifies the credentials provider searches the config file.
    #[tokio::test]
    async fn profile_credentials_in_config_with_both_files() {
        init_dummy_tracing_subscriber();

        let config = profile_client_config(
            Some("./test_data/test_config_creds_in_config/config"),
            Some("./test_data/test_config_creds_in_config/credentials"),
            "creds-in-config",
            None,
        );

        let sdk_config = config.load_sdk_config().await;
        let provider = sdk_config.credentials_provider().unwrap();
        let creds = provider.provide_credentials().await.unwrap();

        // "creds-in-config" profile only exists in the config file,
        // so credentials must come from there.
        assert_eq!(creds.access_key_id(), "config_file_access_key");
        assert_eq!(creds.secret_access_key(), "config_file_secret_key");
    }

    /// Default profile — both files provided, credentials from credentials file.
    #[tokio::test]
    async fn profile_default_credentials_with_both_files() {
        init_dummy_tracing_subscriber();

        let config = profile_client_config(
            Some("./test_data/test_config/config"),
            Some("./test_data/test_config/credentials"),
            "default",
            None,
        );

        let sdk_config = config.load_sdk_config().await;
        let provider = sdk_config.credentials_provider().unwrap();
        let creds = provider.provide_credentials().await.unwrap();

        assert_eq!(creds.access_key_id(), "my_default_profile_access_key");
        assert_eq!(
            creds.secret_access_key(),
            "my_default_profile_secret_access_key"
        );
        assert_eq!(
            creds.session_token(),
            Some("my_default_profile_session_token")
        );
    }

    /// Default profile — region from config file.
    #[tokio::test]
    async fn profile_default_region_from_config_file() {
        init_dummy_tracing_subscriber();

        let config = profile_client_config(
            Some("./test_data/test_config/config"),
            Some("./test_data/test_config/credentials"),
            "default",
            None,
        );

        let sdk_config = config.load_sdk_config().await;

        assert_eq!(sdk_config.region().unwrap().to_string(), "us-west-1");
    }

    /// CLI region overrides config file region.
    #[tokio::test]
    async fn profile_cli_region_overrides_config_file() {
        init_dummy_tracing_subscriber();

        let config = profile_client_config(
            Some("./test_data/test_config/config"),
            Some("./test_data/test_config/credentials"),
            "aws",
            Some("cli-override-region"),
        );

        let sdk_config = config.load_sdk_config().await;

        assert_eq!(
            sdk_config.region().unwrap().to_string(),
            "cli-override-region"
        );
    }

    /// Helper: a profile-based ClientConfig for the test config files, without `--target-endpoint-url`.
    fn test_profile_client_config(profile_name: &str) -> ClientConfig {
        let mut config = profile_client_config(
            Some("./test_data/test_config/config"),
            Some("./test_data/test_config/credentials"),
            profile_name,
            None,
        );
        config.endpoint_url = None;
        config
    }

    /// Helper: the endpoint URL the S3 client uses: the explicit one, otherwise the one in the
    /// `[services ...]` section of the profile.
    fn resolve_endpoint_url(sdk_config: &SdkConfig) -> Option<String> {
        if let Some(endpoint_url) = sdk_config.endpoint_url() {
            return Some(endpoint_url.to_string());
        }

        let service_config_key = aws_types::service_config::ServiceConfigKey::builder()
            .service_id("S3")
            .env("AWS_ENDPOINT_URL")
            .profile("endpoint_url")
            .build()
            .unwrap();
        sdk_config
            .service_config()
            .and_then(|service_config| service_config.load_config(service_config_key))
    }

    #[tokio::test]
    async fn create_client_from_profile_with_services_endpoint_url() {
        // `--target-profile` must select the profile for the whole SDK config, not only for
        // the credentials and the region. Otherwise `endpoint_url` in the `[services ...]`
        // section the profile refers to is ignored.
        init_dummy_tracing_subscriber();

        let config = test_profile_client_config("with_services");

        // `AWS_ENDPOINT_URL`/`AWS_ENDPOINT_URL_S3` of the host take precedence over the
        // profile, so they are kept out of this load.
        let sdk_config = config
            .build_sdk_config_loader()
            .empty_test_environment()
            .load()
            .await;

        assert_eq!(
            resolve_endpoint_url(&sdk_config),
            Some("https://services.endpoint.local".to_string())
        );
        assert_eq!(sdk_config.region().unwrap().to_string(), "eu-west-1");
    }

    #[tokio::test]
    async fn force_path_style_from_profile_addressing_style() {
        // `s3.addressing_style = path` in the profile is honored, as the AWS CLI does.
        init_dummy_tracing_subscriber();

        let config = test_profile_client_config("with_path_style");

        assert!(config.resolve_force_path_style(None).await);
    }

    #[tokio::test]
    async fn force_path_style_not_set_by_other_addressing_styles() {
        init_dummy_tracing_subscriber();

        // `virtual` (and `auto`) keep the SDK default.
        let config = test_profile_client_config("with_virtual_style");
        assert!(!config.resolve_force_path_style(None).await);

        // No `s3` settings in the profile.
        let config = test_profile_client_config("aws");
        assert!(!config.resolve_force_path_style(None).await);

        // The profile does not exist.
        let config = test_profile_client_config("no_such_profile");
        assert!(!config.resolve_force_path_style(None).await);
    }

    #[tokio::test]
    async fn force_path_style_option_takes_precedence_over_profile() {
        init_dummy_tracing_subscriber();

        let mut config = test_profile_client_config("with_virtual_style");
        config.force_path_style = true;

        assert!(config.resolve_force_path_style(None).await);
    }

    #[tokio::test]
    async fn force_path_style_from_profile_ignored_with_accelerate() {
        // The SDK rejects path-style addressing with Transfer Acceleration.
        init_dummy_tracing_subscriber();

        let mut config = test_profile_client_config("with_path_style");
        config.accelerate = true;

        assert!(!config.resolve_force_path_style(None).await);
        assert!(!config.resolve_force_path_style(Some("my-bucket")).await);
    }

    #[tokio::test]
    async fn force_path_style_from_profile_ignored_with_arn_bucket() {
        // The SDK rejects path-style addressing with a bucket given as an ARN.
        init_dummy_tracing_subscriber();

        let config = test_profile_client_config("with_path_style");

        assert!(
            !config
                .resolve_force_path_style(Some(
                    "arn:aws:s3:us-east-1:111111111111:accesspoint/my-access-point"
                ))
                .await
        );
        assert!(config.resolve_force_path_style(Some("my-bucket")).await);
    }

    #[tokio::test]
    async fn force_path_style_option_kept_with_accelerate_and_arn_bucket() {
        // The explicit option is not overridden.
        init_dummy_tracing_subscriber();

        let mut config = test_profile_client_config("with_path_style");
        config.force_path_style = true;
        config.accelerate = true;

        assert!(
            config
                .resolve_force_path_style(Some(
                    "arn:aws:s3:us-east-1:111111111111:accesspoint/my-access-point"
                ))
                .await
        );
    }

    fn create_client_config_without_profile(
        credential: crate::types::S3Credentials,
    ) -> ClientConfig {
        let mut config = profile_client_config(
            Some("./test_data/test_config/config_with_default_services"),
            Some("./test_data/test_config/credentials"),
            "unused",
            None,
        );
        config.endpoint_url = None;
        config.credential = credential;
        config
    }

    // The environment of the host (e.g. AWS_PROFILE, AWS_REGION, AWS_ENDPOINT_URL) is kept out of
    // this load.
    async fn load_sdk_config_without_host_env(config: &ClientConfig) -> SdkConfig {
        config
            .build_sdk_config_loader()
            .empty_test_environment()
            .load()
            .await
    }

    #[tokio::test]
    async fn custom_files_used_without_profile() {
        // Without --target-profile, --aws-config-file and --aws-shared-credentials-file must
        // still be read, as AWS_CONFIG_FILE and AWS_SHARED_CREDENTIALS_FILE are. Otherwise the
        // endpoint, the region and the credentials silently come from ~/.aws instead.
        init_dummy_tracing_subscriber();

        let config =
            create_client_config_without_profile(crate::types::S3Credentials::FromEnvironment);
        let sdk_config = load_sdk_config_without_host_env(&config).await;

        assert_eq!(sdk_config.region().unwrap().to_string(), "eu-central-1");
        assert_eq!(
            resolve_endpoint_url(&sdk_config),
            Some("https://default.endpoint.local".to_string())
        );

        let credentials = sdk_config
            .credentials_provider()
            .unwrap()
            .provide_credentials()
            .await
            .unwrap();
        assert_eq!(credentials.access_key_id(), "my_default_profile_access_key");
        assert_eq!(
            credentials.secret_access_key(),
            "my_default_profile_secret_access_key"
        );
    }

    #[tokio::test]
    async fn custom_files_used_with_access_keys() {
        // The region provider reads AWS_PROFILE of the process, not of the loader. Run the test
        // again without the variable if the host sets it.
        if std::env::var_os("AWS_PROFILE").is_some() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "--nocapture"])
                .arg("storage::s3::client_builder::tests::custom_files_used_with_access_keys")
                .env_remove("AWS_PROFILE")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{stdout}{stderr}");
            assert!(stdout.contains("1 passed"), "{stdout}{stderr}");
            return;
        }

        // The access keys of the command line are used, and the other settings come from the
        // custom files.
        init_dummy_tracing_subscriber();

        let config =
            create_client_config_without_profile(crate::types::S3Credentials::Credentials {
                access_keys: AccessKeys {
                    access_key: "my_access_key".to_string(),
                    secret_access_key: "my_secret_access_key".to_string(),
                    session_token: None,
                },
            });
        let sdk_config = load_sdk_config_without_host_env(&config).await;

        assert_eq!(sdk_config.region().unwrap().to_string(), "eu-central-1");
        assert_eq!(
            resolve_endpoint_url(&sdk_config),
            Some("https://default.endpoint.local".to_string())
        );

        let credentials = sdk_config
            .credentials_provider()
            .unwrap()
            .provide_credentials()
            .await
            .unwrap();
        assert_eq!(credentials.access_key_id(), "my_access_key");
    }

    #[tokio::test]
    async fn explicit_region_and_endpoint_url_take_precedence_over_custom_files_without_profile() {
        init_dummy_tracing_subscriber();

        let mut config =
            create_client_config_without_profile(crate::types::S3Credentials::FromEnvironment);
        config.region = Some("my-region".to_string());
        config.endpoint_url = Some("https://my.endpoint.local".to_string());
        let sdk_config = load_sdk_config_without_host_env(&config).await;

        assert_eq!(sdk_config.region().unwrap().to_string(), "my-region");
        assert_eq!(
            resolve_endpoint_url(&sdk_config),
            Some("https://my.endpoint.local".to_string())
        );
    }

    #[tokio::test]
    async fn build_profile_files_with_one_file_only() {
        // The default location of the other kind is included, so that e.g.
        // `--aws-config-file` alone does not drop `~/.aws/credentials`. The default location
        // of the specified kind is not read.
        init_dummy_tracing_subscriber();

        // An in-memory file system and environment, so that the files of the host do not
        // take part.
        //
        // The SDK expands `~/.aws/config` by pushing each component onto the home directory,
        // so the separators are the platform's own (`/home\.aws\config` on Windows). The
        // in-memory file system looks paths up exactly, so the default paths are built the
        // same way.
        let home = "/home";
        let default_config_file = std::path::Path::new(home).join(".aws").join("config");
        let default_credentials_file = std::path::Path::new(home).join(".aws").join("credentials");
        let fs = Fs::from_slice(&[
            (
                "/custom/config",
                "[profile p]\nregion = custom-config-region\n",
            ),
            (
                "/custom/credentials",
                "[p]\naws_access_key_id = custom_credentials_key\n",
            ),
            (
                default_config_file.to_str().unwrap(),
                "[profile p]\nregion = default-config-region\noutput = json\n",
            ),
            (
                default_credentials_file.to_str().unwrap(),
                "[p]\naws_access_key_id = default_credentials_key\naws_session_token = default_credentials_token\n",
            ),
        ]);
        let env = Env::from_slice(&[("HOME", home)]);
        let load_profile = |config: ClientConfig| {
            let fs = fs.clone();
            let env = env.clone();
            async move {
                let profile_files = config.build_profile_files().unwrap();
                aws_config::profile::load(&fs, &env, &profile_files, Some(Cow::Borrowed("p")))
                    .await
                    .unwrap()
            }
        };

        // `--aws-config-file` only: the default credentials file is read, the default config
        // file is not.
        let profile_set = load_profile(profile_client_config(
            Some("/custom/config"),
            None,
            "p",
            None,
        ))
        .await;
        assert_eq!(profile_set.get("region"), Some("custom-config-region"));
        assert_eq!(
            profile_set.get("aws_access_key_id"),
            Some("default_credentials_key")
        );
        assert_eq!(profile_set.get("output"), None);

        // `--aws-shared-credentials-file` only: the default config file is read, the default
        // credentials file is not.
        let profile_set = load_profile(profile_client_config(
            None,
            Some("/custom/credentials"),
            "p",
            None,
        ))
        .await;
        assert_eq!(
            profile_set.get("aws_access_key_id"),
            Some("custom_credentials_key")
        );
        assert_eq!(profile_set.get("aws_session_token"), None);
        assert_eq!(profile_set.get("region"), Some("default-config-region"));

        // Neither: the SDK defaults are used.
        let config = profile_client_config(None, None, "p", None);
        assert!(config.build_profile_files().is_none());
    }

    fn access_keys() -> crate::types::S3Credentials {
        crate::types::S3Credentials::Credentials {
            access_keys: AccessKeys {
                access_key: "my_access_key".to_string(),
                secret_access_key: "my_secret_access_key".to_string(),
                session_token: None,
            },
        }
    }

    fn check_config(
        config_file: Option<&str>,
        credentials_file: Option<&str>,
        credential: crate::types::S3Credentials,
    ) -> ClientConfig {
        let mut config = profile_client_config(config_file, credentials_file, "unused", None);
        config.credential = credential;
        config
    }

    #[tokio::test]
    async fn check_profile_files_rejects_missing_custom_file_with_every_credential() {
        let fs = Fs::from_slice(&[]);
        let env = Env::from_slice(&[]);
        for credential in [
            access_keys(),
            crate::types::S3Credentials::FromEnvironment,
            crate::types::S3Credentials::Profile("p".to_string()),
        ] {
            for (config_file, credentials_file) in
                [(Some("/missing"), None), (None, Some("/missing"))]
            {
                let error = check_config(config_file, credentials_file, credential.clone())
                    .check_profile_files_with(&fs, &env)
                    .await
                    .unwrap_err();
                assert!(error.to_string().contains("/missing"), "{error}");
                assert_eq!(crate::types::error::exit_code_from_error(&error), 2);
            }
        }
    }

    #[tokio::test]
    async fn check_profile_files_rejects_undefined_profile() {
        let fs = Fs::from_slice(&[
            (
                "/config",
                "[default]\nregion = r\n[profile p]\nregion = r\n",
            ),
            ("/credentials", "[work]\naws_access_key_id = k\n"),
        ]);

        // Defined nowhere.
        let env = Env::from_slice(&[("AWS_PROFILE", "nonexistent")]);
        let config = check_config(Some("/config"), None, access_keys());
        assert!(config.check_profile_files_with(&fs, &env).await.is_err());

        // AWS_PROFILE is defined only in the credentials file: the custom config file would
        // have no effect.
        let env = Env::from_slice(&[("AWS_PROFILE", "work")]);
        let config = check_config(Some("/config"), Some("/credentials"), access_keys());
        let error = config
            .check_profile_files_with(&fs, &env)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("AWS_PROFILE"), "{error}");

        // An explicit profile may be defined in either file, and overrides AWS_PROFILE.
        let env = Env::from_slice(&[("AWS_PROFILE", "nonexistent")]);
        for (profile, ok) in [("work", true), ("p", true), ("other", false)] {
            let config = check_config(
                Some("/config"),
                Some("/credentials"),
                crate::types::S3Credentials::Profile(profile.to_string()),
            );
            assert_eq!(
                config.check_profile_files_with(&fs, &env).await.is_ok(),
                ok,
                "{profile}"
            );
        }
    }

    #[tokio::test]
    async fn check_profile_files_accepts_valid_files() {
        let fs = Fs::from_slice(&[
            (
                "/config",
                "[default]\nregion = r\n[profile p]\nregion = r\n",
            ),
            ("/empty", ""),
        ]);
        for (file, env) in [
            ("/config", Env::from_slice(&[])),
            ("/config", Env::from_slice(&[("AWS_PROFILE", "p")])),
            ("/empty", Env::from_slice(&[])),
        ] {
            let warnings = check_config(Some(file), None, access_keys())
                .check_profile_files_with(&fs, &env)
                .await
                .unwrap();
            assert!(warnings.is_empty(), "{warnings:?}");
        }

        // Without custom files, the profile is left to the SDK.
        let env = Env::from_slice(&[("AWS_PROFILE", "nonexistent")]);
        let config = check_config(None, None, access_keys());
        assert!(
            config
                .check_profile_files_with(&fs, &env)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn check_profile_files_warns_of_missing_file_in_env() {
        let home = "/home";
        let file = Path::new(home).join("config");
        let fs = Fs::from_slice(&[(file.to_str().unwrap(), ""), ("/custom", "")]);
        let config = check_config(None, None, access_keys());

        for name in ["AWS_CONFIG_FILE", "AWS_SHARED_CREDENTIALS_FILE"] {
            let env = Env::from_slice(&[("HOME", home), (name, "~/missing")]);
            let warnings = config.check_profile_files_with(&fs, &env).await.unwrap();
            assert_eq!(warnings.len(), 1);
            assert!(warnings[0].contains(name), "{warnings:?}");

            // `~` is expanded as the SDK does.
            let env = Env::from_slice(&[("HOME", home), (name, "~/config")]);
            let warnings = config.check_profile_files_with(&fs, &env).await.unwrap();
            assert!(warnings.is_empty(), "{warnings:?}");
        }

        // The variable is not read if the option is specified.
        let env = Env::from_slice(&[("AWS_CONFIG_FILE", "/missing")]);
        let warnings = check_config(Some("/custom"), None, access_keys())
            .check_profile_files_with(&fs, &env)
            .await
            .unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn parse_addressing_style_from_s3_settings() {
        assert_eq!(
            parse_s3_addressing_style("\naddressing_style = path"),
            Some("path")
        );
        assert_eq!(
            parse_s3_addressing_style("\nmax_concurrent_requests = 20\naddressing_style=virtual"),
            Some("virtual")
        );
        assert_eq!(
            parse_s3_addressing_style("\nmax_concurrent_requests = 20"),
            None
        );
        assert_eq!(parse_s3_addressing_style(""), None);
    }

    #[tokio::test]
    async fn create_client_from_environment() {
        init_dummy_tracing_subscriber();

        let client_config = ClientConfig {
            client_config_location: ClientConfigLocation {
                aws_config_file: None,
                aws_shared_credentials_file: None,
            },
            credential: crate::types::S3Credentials::FromEnvironment,
            region: Some("us-east-1".to_string()),
            endpoint_url: Some("https://my.endpoint.local".to_string()),
            force_path_style: false,
            retry_config: crate::config::RetryConfig {
                aws_max_attempts: 3,
                initial_backoff_milliseconds: 100,
            },
            cli_timeout_config: crate::config::CLITimeoutConfig {
                operation_timeout_milliseconds: None,
                operation_attempt_timeout_milliseconds: None,
                connect_timeout_milliseconds: None,
                read_timeout_milliseconds: None,
            },
            disable_stalled_stream_protection: false,
            request_checksum_calculation: RequestChecksumCalculation::WhenRequired,
            accelerate: false,
            request_payer: None,
        };

        let client = client_config.create_client().await;

        assert_eq!(
            client.config().region().unwrap().to_string(),
            "us-east-1".to_string()
        );
    }
}
