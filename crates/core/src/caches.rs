//! Caches of developer tools, by the exact place each tool uses unless it is told
//! otherwise. They are not leftovers: the tools fill them again. Only caches that
//! hold nothing but copies are here, so not Maven's repository (it also holds what
//! was built on this PC) and no downloaded AI models.

use crate::paths::{is_within, normalize};

/// The folder a cache's path starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Base {
    /// `%USERPROFILE%`
    Profile,
    /// `%LOCALAPPDATA%`
    Local,
}

impl Base {
    pub fn variable(self) -> &'static str {
        match self {
            Base::Profile => "USERPROFILE",
            Base::Local => "LOCALAPPDATA",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolCache {
    /// The tool, as the card is called.
    pub tool: &'static str,
    pub base: Base,
    pub path: &'static str,
    /// What is in it and what happens without it, in plain words.
    pub again: &'static str,
}

const fn cache(
    tool: &'static str,
    base: Base,
    path: &'static str,
    again: &'static str,
) -> ToolCache {
    ToolCache {
        tool,
        base,
        path,
        again,
    }
}

pub const CACHES: &[ToolCache] = &[
    cache("npm", Base::Local, "npm-cache", "Downloaded packages. npm downloads them again when a project needs them."),
    cache("Yarn", Base::Local, r"Yarn\Cache", "Downloaded packages. Yarn downloads them again when a project needs them."),
    cache("pnpm", Base::Local, r"pnpm\store", "Downloaded packages. pnpm downloads them again when a project needs them. Projects keep the copies they already have."),
    cache("Bun", Base::Profile, r".bun\install\cache", "Downloaded packages. Bun downloads them again when a project needs them."),
    cache("pip", Base::Local, r"pip\cache", "Downloaded Python packages. pip downloads or builds them again when you install them."),
    cache("uv", Base::Local, r"uv\cache", "Downloaded Python packages. uv downloads or builds them again when a project needs them."),
    cache("Cargo", Base::Profile, r".cargo\registry", "Downloaded Rust packages. Cargo downloads them again at the next build."),
    cache("Go modules", Base::Profile, r"go\pkg\mod", "Downloaded Go modules. Go downloads them again at the next build."),
    cache("Go build", Base::Local, "go-build", "Results of earlier Go builds. The next build of each project starts from scratch and takes longer."),
    cache("NuGet packages", Base::Profile, r".nuget\packages", "Downloaded .NET packages. Projects don't build until NuGet has downloaded them again."),
    cache("NuGet downloads", Base::Local, r"NuGet\v3-cache", "Answers from package servers. NuGet asks for them again."),
    cache("Gradle", Base::Profile, r".gradle\caches", "Downloaded libraries and results of earlier builds. Gradle downloads and builds them again, so the next build takes longer."),
    cache("Playwright", Base::Local, "ms-playwright", "Browsers for tests. Tests don't run until you download them again with \"playwright install\"."),
    cache("Cypress", Base::Local, r"Cypress\Cache", "The Cypress app itself, in each version you used. Tests don't run until you download it again with \"cypress install\"."),
    cache("Electron", Base::Local, r"electron\Cache", "Downloaded Electron versions. They are downloaded again when a project needs them."),
    cache("electron-builder", Base::Local, r"electron-builder\Cache", "Downloaded build tools. electron-builder downloads them again at the next build."),
    cache("node-gyp", Base::Local, r"node-gyp\Cache", "Files for building Node.js add-ons. node-gyp downloads them again when it needs them."),
];

impl ToolCache {
    /// Its full path, from what the base folder is on this PC.
    pub fn full_path(&self, base: &str) -> String {
        format!(r"{}\{}", base.trim_end_matches('\\'), self.path)
    }
}

/// The cache at exactly this path, if any. `env` gives the base folders.
pub fn at(path: &str, env: &dyn Fn(&str) -> Option<String>) -> Option<&'static ToolCache> {
    let p = normalize(path);
    CACHES.iter().find(|c| {
        env(c.base.variable()).is_some_and(|b| {
            !b.is_empty() && is_within(path, &b) && normalize(&c.full_path(&b)) == p
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_places_only() {
        let env = |n: &str| match n {
            "USERPROFILE" => Some(r"C:\Users\Ann".to_string()),
            "LOCALAPPDATA" => Some(r"C:\Users\Ann\AppData\Local".to_string()),
            _ => None,
        };
        let tool = |p: &str| at(p, &env).map(|c| c.tool);
        assert_eq!(tool(r"c:\users\ann\.cargo\Registry\"), Some("Cargo"));
        assert_eq!(tool(r"C:\Users\Ann\AppData\Local\npm-cache"), Some("npm"));
        assert_eq!(tool(r"C:\Users\Ann\.cargo"), None);
        assert_eq!(tool(r"C:\Users\Ann\.cargo\registry\src"), None);
        assert_eq!(tool(r"D:\Users\Ann\.cargo\registry"), None);
        assert_eq!(at(r"C:\Users\Ann\.cargo\registry", &|_| None), None);
    }

    #[test]
    fn each_place_is_deep_enough_and_listed_once() {
        for (i, c) in CACHES.iter().enumerate() {
            assert!(!c.path.is_empty() && !c.path.contains("..") && !c.path.contains('*'));
            assert!(c.again.ends_with('.'), "{}", c.tool);
            assert!(!CACHES[..i]
                .iter()
                .any(|o| o.base == c.base && is_within(c.path, o.path)));
        }
    }
}
