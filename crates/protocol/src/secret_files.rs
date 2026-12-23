//! The files no agent is pointed at and no copy Helmsmith makes carries: the
//! default secret files, git's own files, and the keys in the home folder of
//! the OS user the daemon runs as. One list, for every use.

use std::path::{Component, Path};

/// The secret files by default, matched against a file's name
/// ([`name_matches`]); [`NOT_SECRET_FILES`] are never secret by these.
pub const DEFAULT_SECRET_FILES: [&str; 12] = [
    ".env",
    ".env.*",
    "*.pem",
    "*.key",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    "*.ppk",
    ".npmrc",
    ".netrc",
    "credentials.json",
];

/// Names `.env.*` never matches: templates are meant to be committed and read.
pub const NOT_SECRET_FILES: [&str; 3] = [".env.example", ".env.sample", ".env.template"];

/// The home folder's keys, relative to the home; a folder ends with `/`.
pub const HOME_SECRET_PATHS: [&str; 6] = [
    ".ssh/",
    ".aws/",
    ".netrc",
    ".npmrc",
    ".config/gh/",
    ".docker/config.json",
];

/// Whether `name` matches `pattern`: `*` any run of characters, `?` one,
/// ASCII case ignored.
pub fn name_matches(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    // The last `*` seen, and where in `name` its run would end next.
    let (mut p, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, n));
                p += 1;
            }
            Some(&c) if c == '?' || c.eq_ignore_ascii_case(&name[n]) => {
                p += 1;
                n += 1;
            }
            _ => match star {
                Some((at, from)) => {
                    p = at + 1;
                    n = from + 1;
                    star = Some((at, from + 1));
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

/// Whether `name` is a private key's file as OpenSSH names them: `id_`
/// followed by ASCII letters, digits and `_` only, so `id_ed25519_sk` is
/// one and `id_rsa.pub` is not.
pub fn is_private_key_name(name: &str) -> bool {
    name.get(..3)
        .is_some_and(|start| start.eq_ignore_ascii_case("id_"))
        && name.len() > 3
        && name[3..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Whether the file named `name` is secret: a default (`NOT_SECRET_FILES`
/// excepted), a private key ([`is_private_key_name`]), or one of `patterns`,
/// which may name a template.
pub fn is_secret_file(name: &str, patterns: &[String]) -> bool {
    let template = NOT_SECRET_FILES
        .iter()
        .any(|t| t.eq_ignore_ascii_case(name));
    let by_default = !template
        && (DEFAULT_SECRET_FILES.iter().any(|p| name_matches(p, name))
            || is_private_key_name(name));
    by_default || patterns.iter().any(|p| name_matches(p, name))
}

/// Whether a `/`-separated relative path has a segment `.git`, in any case.
pub fn is_git_path(path: &str) -> bool {
    path.split('/').any(|s| s.eq_ignore_ascii_case(".git"))
}

/// Whether `file` lies at or under one of [`HOME_SECRET_PATHS`] in `home`
/// (both canonical), ASCII case ignored past the home.
pub fn is_home_secret(home: &Path, file: &Path) -> bool {
    let Ok(rest) = file.strip_prefix(home) else {
        return false;
    };
    let rest: Vec<&str> = rest
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    HOME_SECRET_PATHS.iter().any(|secret| {
        let folder = secret.ends_with('/');
        let parts: Vec<&str> = secret.trim_end_matches('/').split('/').collect();
        let fits = if folder {
            rest.len() >= parts.len()
        } else {
            rest.len() == parts.len()
        };
        fits && parts
            .iter()
            .zip(&rest)
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn a_pattern_matches_a_name_in_any_case() {
        assert!(name_matches("*.vault", "A.VAULT"));
        assert!(name_matches("*.vault", "x.vault"));
        assert!(!name_matches("*.vault", "x.vault.txt"));
        assert!(name_matches("id_?sa", "id_rsa"));
        assert!(!name_matches("id_?sa", "id_rrsa"));
        assert!(name_matches(".env.*", ".ENV.Production"));
        assert!(!name_matches(".env.*", ".env"));
        assert!(name_matches("*", ""));
        assert!(name_matches("a*b*c", "aXXbYYc"));
        assert!(!name_matches("a*b*c", "aXXbYY"));
    }

    #[test]
    fn the_defaults_are_secret_in_any_case_and_templates_are_not() {
        for name in [
            ".env",
            ".ENV.production",
            "key.pem",
            "a.KEY",
            "id_rsa",
            "id_ed25519",
            "x.ppk",
            ".npmrc",
            ".netrc",
            "credentials.json",
        ] {
            assert!(is_secret_file(name, &[]), "{name}");
        }
        for name in [
            ".env.example",
            ".ENV.Sample",
            ".env.template",
            "env",
            "a.pem.txt",
            "design.md",
        ] {
            assert!(!is_secret_file(name, &[]), "{name}");
        }
        assert_eq!(DEFAULT_SECRET_FILES.len(), 12);
    }

    #[test]
    fn private_keys_are_secret_and_pub_files_are_not() {
        for name in ["id_ed25519_sk", "id_github", "ID_ECDSA_SK", "id_rsa2"] {
            assert!(is_private_key_name(name), "{name}");
            assert!(is_secret_file(name, &[]), "{name}");
        }
        for name in [
            "id_rsa.pub",
            "id_ed25519_sk.pub",
            "id_",
            "id-rsa",
            "my_id_rsa",
        ] {
            assert!(!is_secret_file(name, &[]), "{name}");
        }
        assert!(!is_private_key_name("id_rsa.pub"));
        assert!(!is_private_key_name("id_"));
    }

    #[test]
    fn a_pushed_pattern_is_secret_and_may_name_a_template() {
        let patterns = vec!["*.vault".to_owned(), ".env.example".to_owned()];
        assert!(is_secret_file("a.VAULT", &patterns));
        assert!(is_secret_file(".env.example", &patterns));
        assert!(!is_secret_file(".env.sample", &patterns));
    }

    #[test]
    fn git_paths_are_any_dot_git_segment() {
        for path in [".git", ".git/config", "x/.Git/config", "a/b/.GIT", ".git/"] {
            assert!(is_git_path(path), "{path}");
        }
        for path in [
            ".github/workflows/shop-ci.yml",
            "x.git",
            "git/config",
            ".gitignore",
            "a/.gitkeep",
        ] {
            assert!(!is_git_path(path), "{path}");
        }
    }

    #[test]
    fn home_secrets_are_the_six_paths_under_the_home() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let h = tmp.path();
        for rel in [
            ".ssh/config",
            ".ssh",
            ".aws/credentials",
            ".config/gh/hosts.yml",
            ".docker/config.json",
            ".netrc",
            ".npmrc",
            ".SSH/id_rsa",
        ] {
            assert!(is_home_secret(h, &h.join(rel)), "{rel}");
        }
        for rel in [
            ".config/other",
            ".docker/other.json",
            "code/.ssh-notes.md",
            "code/.ssh/config",
            ".netrc.d/x",
            "",
        ] {
            assert!(!is_home_secret(h, &h.join(rel)), "{rel}");
        }
        assert!(!is_home_secret(h, Path::new("/elsewhere/.ssh/config")));
        assert_eq!(HOME_SECRET_PATHS.len(), 6);
    }
}
