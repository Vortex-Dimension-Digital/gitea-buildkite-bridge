//! Which repository a Git remote names, however it is written.

use reqwest::Url;

/// `host/owner/name`, lowercase, for any way of writing a Git remote: HTTPS, `ssh://`,
/// scp-like (`git@host:owner/name.git`), with or without `.git`. The HTTPS and SSH remotes of
/// one repository give the same key, so they compare equal.
pub(crate) fn repository_key(remote: &str) -> Option<String> {
    let (host, path) = if remote.contains("://") {
        let url = Url::parse(remote).ok()?;
        (url.host_str()?.to_owned(), url.path().to_owned())
    } else {
        let (authority, path) = remote.split_once(':')?;
        let host = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host);
        if host.is_empty() || host.contains('/') {
            return None;
        }
        (host.to_owned(), path.to_owned())
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    path.contains('/')
        .then(|| format!("{host}/{path}").to_lowercase())
}

/// The repository's `owner/name`: the last two segments of its path.
pub(crate) fn repository_full_name(remote: &str) -> Option<String> {
    let key = repository_key(remote)?;
    let mut segments = key.rsplitn(3, '/');
    let name = segments.next()?;
    let owner = segments.next()?;
    Some(format!("{owner}/{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_way_of_writing_a_remote_gives_its_key() {
        for (remote, key) in [
            (
                "https://gitea.example.com/acme/app.git",
                "gitea.example.com/acme/app",
            ),
            (
                "https://gitea.example.com/acme/app",
                "gitea.example.com/acme/app",
            ),
            (
                "https://ci:token@gitea.example.com/Acme/App.git",
                "gitea.example.com/acme/app",
            ),
            (
                "git@gitea.example.com:acme/app.git",
                "gitea.example.com/acme/app",
            ),
            ("gitea.example.com:acme/app", "gitea.example.com/acme/app"),
            (
                "ssh://git@gitea.example.com:2222/acme/app.git",
                "gitea.example.com/acme/app",
            ),
            (
                "https://example.com/gitea/acme/app.git/",
                "example.com/gitea/acme/app",
            ),
        ] {
            assert_eq!(repository_key(remote).as_deref(), Some(key), "{remote}");
        }
    }

    #[test]
    fn what_names_no_repository_has_no_key() {
        for remote in [
            "",
            "not a url",
            "https://gitea.example.com/",
            "git@gitea.example.com:app",
        ] {
            assert_eq!(repository_key(remote), None, "{remote:?}");
        }
    }

    #[test]
    fn full_name_is_the_last_two_segments_of_the_path() {
        assert_eq!(
            repository_full_name("https://example.com/gitea/acme/app.git").as_deref(),
            Some("acme/app")
        );
        assert_eq!(
            repository_full_name("git@gitea.example.com:acme/app.git").as_deref(),
            Some("acme/app")
        );
    }
}
