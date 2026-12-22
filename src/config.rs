use clap::{Parser, builder::NonEmptyStringValueParser};
use reqwest::Url;

/// Run Buildkite builds for Gitea and Forgejo repositories, and report their status back as
/// commit statuses. Every setting can be given as an environment variable instead.
#[derive(Parser)]
#[command(about, long_about = None)]
pub struct Config {
    /// Port to listen on.
    #[arg(long, env = "PORT", default_value_t = 8080)]
    pub port: u16,

    /// Base URL of the Gitea or Forgejo instance, such as `https://gitea.example.com`.
    #[arg(long, env = "GITEA_URL", value_parser = http_url)]
    pub gitea_url: Url,

    /// Gitea access token with the `write:repository` scope.
    #[arg(long, env = "GITEA_TOKEN", hide_env_values = true, value_parser = NonEmptyStringValueParser::new())]
    pub gitea_token: String,

    /// Secret of the Gitea webhooks.
    #[arg(long, env = "GITEA_WEBHOOK_SECRET", hide_env_values = true, value_parser = NonEmptyStringValueParser::new())]
    pub gitea_webhook_secret: String,

    /// Slug of the Buildkite organization, as in `buildkite.com/<slug>`.
    #[arg(long, env = "BUILDKITE_ORGANIZATION", value_parser = NonEmptyStringValueParser::new())]
    pub buildkite_organization: String,

    /// Buildkite API access token with the `read_pipelines` and `write_builds` scopes.
    #[arg(long, env = "BUILDKITE_API_TOKEN", hide_env_values = true, value_parser = NonEmptyStringValueParser::new())]
    pub buildkite_api_token: String,

    /// Token of the Buildkite webhook notification service.
    #[arg(long, env = "BUILDKITE_WEBHOOK_TOKEN", hide_env_values = true, value_parser = NonEmptyStringValueParser::new())]
    pub buildkite_webhook_token: String,

    /// Buildkite's REST API. Not a setting: the tests point it at a fake.
    #[arg(skip = Url::parse("https://api.buildkite.com").expect("a valid URL"))]
    pub buildkite_api_url: Url,
}

/// Turns away `gitea.example.com:3000`, which parses as a URL with the scheme
/// `gitea.example.com`.
fn http_url(value: &str) -> Result<Url, &'static str> {
    Url::parse(value)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .ok_or("it has to be an http:// or https:// URL")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_http_urls_are_accepted() {
        assert!(http_url("https://gitea.example.com").is_ok());
        assert!(http_url("http://gitea.svc:3000/gitea/").is_ok());
        assert!(http_url("gitea.example.com").is_err());
        assert!(http_url("gitea.example.com:3000").is_err());
    }
}
