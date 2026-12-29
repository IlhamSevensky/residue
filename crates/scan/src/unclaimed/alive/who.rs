//! Who else may use what a removed app left.
//!
//! For a folder that nobody is known to have made, any app with a similar name counts as
//! its user ([`Alive::claim`]). Here a removed app is known to have had it, so the other
//! one is asked for more: could it be what uses this? When it could and nothing shows it,
//! that is a doubt, and the person decides.

use residue_core::names::{clean_app_name, Likeness, Name};
use residue_core::paths::{is_within, normalize};
use residue_core::*;

use super::{holds, key, similar_name, Alive, Claim, Holder};
use crate::Scan;

/// Something on the record of a removed app.
pub(crate) struct Left<'a> {
    pub path: Option<&'a str>,
    pub name: Name,
    /// The removed app's maker, as [`key`] writes it.
    pub maker: &'a str,
    /// The app's own entry says that it was installed in this folder.
    pub installed_in: bool,
    /// It is in the folder or key of the app's maker.
    pub in_makers: bool,
    /// It has the whole name of the app, not only that of one of its programs.
    pub apps_name: bool,
    /// It has exactly one of the app's names. A longer one can be a part of another app.
    pub exact: bool,
    /// The app's installer was seen making it. That tells who made it and not who uses it
    /// now, so it turns some answers from "in use" to "may be in use", and none to "free"
    /// on its own.
    pub made: bool,
}

pub(crate) enum User {
    /// Something else uses it, or can't be told from what does.
    Is(Claim),
    /// Something else may use it too. The words say who and why.
    May(Evidence),
    /// Nobody does. Something may have a name that looks alike, which is worth telling.
    Nobody(Option<Evidence>),
}

impl Holder {
    fn claim(&self) -> Claim {
        match self {
            Holder::App(a) => Claim::App(a.clone()),
            Holder::Maker(a) => Claim::Maker(a.clone()),
            Holder::Thing(what) => Claim::Thing(what.clone()),
        }
    }

    /// An app's maker is where the app is.
    pub(super) fn is_with(&self, other: &Holder) -> bool {
        let app = |h: &Holder| match h {
            Holder::App(a) | Holder::Maker(a) => Some(a.clone()),
            Holder::Thing(_) => None,
        };
        self == other || (app(self).is_some() && app(self) == app(other))
    }
}

impl Alive {
    pub(crate) fn user_of(&self, s: &Scan, left: &Left) -> User {
        if let Some(by) = left.path.and_then(|p| self.inside(p)) {
            return User::Is(by.claim());
        }
        let me = &left.name;
        let k = me.key().to_string();
        if let Some((_, app)) = self.recorded.iter().find(|(n, _)| *n == k) {
            return User::Is(Claim::App(app.clone()));
        }
        if let Some(by) = self.exact.get(&k) {
            return User::Is(by.claim());
        }
        if let Some(path) = left.path.filter(|_| left.installed_in) {
            return self.user_of_home(path, me);
        }
        if k.len() < 3 {
            return User::Is(Claim::Short);
        }
        let mut doubt = None;
        for (n, by) in self.names.iter().filter(|(n, _)| holds(n, me)) {
            match self.may_use(s, left, n, by) {
                Some(User::May(e)) => {
                    doubt.get_or_insert(e);
                }
                Some(user) => return user,
                None => {}
            }
        }
        if let Some(e) = doubt {
            return User::May(e);
        }
        let mut downloads = self.downloads.iter();
        let named = downloads.find(|(n, _)| holds(n, me));
        if let Some((_, file)) = named.filter(|_| !left.made) {
            return User::Is(Claim::Download(file.clone()));
        }
        User::Nobody(self.similar_to(std::slice::from_ref(me)))
    }

    /// An installed app of this maker, as [`key`] writes it.
    pub(crate) fn app_of_maker(&self, maker: &str) -> Option<&str> {
        let all = self.makers.iter().filter(|(_, m)| *m == maker);
        all.map(|(app, _)| app.as_str())
            .min()
            .filter(|_| maker.len() >= 3)
    }

    /// An installed app of this maker that says nowhere where it is, so that it can be in any
    /// folder of the maker's apps.
    pub(crate) fn placeless_of_maker(&self, maker: &str) -> Option<&str> {
        let of_maker = self.makers.iter().filter(|(_, m)| *m == maker);
        let mut placeless = of_maker.map(|(app, _)| app.as_str());
        placeless.find(|app| maker.len() >= 3 && self.apps.contains(*app) && !self.has_place(app))
    }

    /// The same for one with this name, whoever made it: "Orbit" next to "Orbit 2". Nothing
    /// that starts it tells the two apart.
    pub(crate) fn placeless_called(&self, name: &Name) -> Option<&str> {
        let is_called = |app: &str| Name::of(&clean_app_name(app)).likeness(name) == Likeness::Same;
        let mut all = self.apps.iter().map(String::as_str);
        all.find(|app| is_called(app) && !self.has_place(app))
    }

    fn has_place(&self, app: &str) -> bool {
        let holder = |by: &Holder| matches!(by, Holder::App(a) if a == app);
        let mut all = self.paths.iter();
        all.any(|(at, by)| holder(by) && !is_of_setups(at))
    }

    /// What has its own things in this folder: an app, when there is one.
    fn inside(&self, path: &str) -> Option<&Holder> {
        let path = normalize(path);
        let in_it = self.paths.iter().filter(|(a, _)| is_within(a, &path));
        let mut first = None;
        for (_, by) in in_it {
            if matches!(by, Holder::App(_)) {
                return Some(by);
            }
            first.get_or_insert(by);
        }
        first
    }

    /// The folder that the removed app was installed in, by its own entry. Another name
    /// holds it only while nobody knows that the other one is somewhere else.
    fn user_of_home(&self, path: &str, me: &Name) -> User {
        let path = normalize(path);
        // "Harbor" as a maker's name says nothing about where "Harbor Mail" was.
        let alike = |n: &Name, by: &Holder| {
            holds(n, me) && (n.key() == me.key() || !matches!(by, Holder::Maker(_)))
        };
        let elsewhere = |by: &Holder| {
            let mut all = self.paths.iter();
            all.any(|(a, b)| b.is_with(by) && !is_within(&path, a) && !is_of_setups(a))
        };
        let mut named = self.names.iter().filter(|(n, by)| alike(n, by)).peekable();
        let first = named.peek().map(|(_, by)| by);
        let told = first.map(|by| similar_name(&is_here(by)));
        match named.find(|(_, by)| !elsewhere(by)) {
            Some((_, by)) => User::Is(by.claim()),
            None => User::Nobody(told.or_else(|| self.similar_to(std::slice::from_ref(me)))),
        }
    }

    /// Whether what is called `n` may use this. `None` when it doesn't.
    fn may_use(&self, s: &Scan, left: &Left, n: &Name, by: &Holder) -> Option<User> {
        let me = &left.name;
        // What starts a program of an installed app is that app's. A service that is
        // called like the removed app says nothing about who uses its folder.
        let app = self.app_behind(by);
        if app
            .as_deref()
            .is_some_and(|a| Name::of(a).likeness(me) == Likeness::Different)
        {
            return None;
        }
        let app = app.map(Holder::App);
        let by = app.as_ref().unwrap_or(by);
        let maker = self.maker_of(s, by);
        let known = maker.as_deref().filter(|_| !left.maker.is_empty());
        let other_maker = known.is_some_and(|m| m != left.maker);
        // Nobody else uses the folder of the removed app's maker.
        if other_maker && left.in_makers {
            return None;
        }
        let same_name = n.key() == me.key();
        match by {
            // "Harbor" holds the maker's own folder. "Harbor Mail" isn't used by Harbor
            // Chat for that.
            Holder::Maker(_) if same_name => Some(User::Is(by.claim())),
            Holder::Maker(_) if left.apps_name || left.made => None,
            Holder::Maker(_) => Some(User::May(may_share(by, true))),
            // The maker's folder came with the app, so what names no maker had none in it.
            Holder::Thing(_) if other_maker || (left.made && left.in_makers && known.is_none()) => {
                Some(User::May(may_share(by, false)))
            }
            Holder::Thing(_) => Some(User::Is(by.claim())),
            Holder::App(_) if same_name => Some(User::Is(by.claim())),
            Holder::App(_) if !left.exact && !left.made => Some(User::Is(by.claim())),
            Holder::App(a) => match (other_maker, self.has_its_own(s, a)) {
                (true, true) => None,
                (true, false) => Some(User::May(may_share(by, false))),
                (false, true) => Some(User::May(may_share(by, true))),
                (false, false) if left.made => Some(User::May(may_share(by, true))),
                (false, false) => Some(User::Is(by.claim())),
            },
        }
    }

    /// The installed app whose programs a service, task or shortcut starts, when it starts
    /// no others.
    fn app_behind(&self, by: &Holder) -> Option<String> {
        if !matches!(by, Holder::Thing(_)) {
            return None;
        }
        let mut starts = self.programs.iter().filter(|(_, b)| b == by);
        let first = self.app_of(&starts.next()?.0)?;
        starts
            .all(|(p, _)| self.app_of(p) == Some(first))
            .then(|| first.to_string())
    }

    /// The maker of an app, or the one that all the programs of something else name.
    fn maker_of(&self, s: &Scan, by: &Holder) -> Option<String> {
        let maker = match by {
            Holder::App(a) | Holder::Maker(a) => self.makers.get(a).cloned(),
            Holder::Thing(_) => {
                let mut all = self.programs.iter().filter(|(_, b)| b == by);
                let named = |p: &str| {
                    let maker = s.view.program_maker(p)?;
                    Some(key(&residue_core::names::clean_publisher(&maker)))
                };
                let first = named(&all.next()?.0)?;
                all.all(|(p, _)| named(p).as_ref() == Some(&first))
                    .then_some(first)
            }
        };
        maker.filter(|m| m.len() >= 3)
    }

    /// Whether an installed app has a folder or settings with exactly its name, in one of
    /// the places where apps keep their data.
    fn has_its_own(&self, s: &Scan, app: &str) -> bool {
        let app = Name::of(app);
        let same = |n: &str| Name::of(n).likeness(&app) == Likeness::Same;
        let programs = |r: &str| normalize(r).contains(r"\program files");
        let mut places = crate::unclaimed::roots(s)
            .into_iter()
            .filter(|r| !programs(r));
        places.any(|r| {
            let dirs = s.view.list_dirs(&r).unwrap_or_default();
            dirs.iter().any(|d| same(&d.name))
        }) || s
            .view
            .user_software_keys()
            .unwrap_or_default()
            .iter()
            .any(|k| same(k))
    }
}

pub(super) fn is_here(by: &Holder) -> String {
    match by {
        Holder::App(a) | Holder::Maker(a) => format!("{a} is installed"),
        Holder::Thing(what) => format!("There is {what}"),
    }
}

fn may_share(by: &Holder, same_maker: bool) -> Evidence {
    let why = match by {
        Holder::App(a) | Holder::Maker(a) if same_maker => {
            format!("{a} is installed too. It has a similar name and the same maker, so it may use this as well")
        }
        Holder::App(a) | Holder::Maker(a) => {
            format!("{a} is installed too. It has a similar name, so it may use this as well")
        }
        Holder::Thing(what) => {
            format!("There is also {what}. It has a similar name, so it may use this as well")
        }
    };
    Evidence::new(EvidenceKind::SimilarName, why)
}

/// Whether setups keep their uninstallers there, which says nothing about where the app is.
pub(crate) fn is_of_setups(path: &str) -> bool {
    let path = format!(r"{}\", normalize(path));
    [
        r"\installshield installation information\",
        r"\package cache\",
    ]
    .iter()
    .any(|p| path.contains(p))
}
