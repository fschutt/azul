//! The vault's content and what the list does with it. The items (logins, cards, notes,
//! identities, SSH keys, their fields, tags, history) are `azpasswordcore::model`, re-exported here
//! under the name they always had: the vault file keeps them in database tables
//! (`azpasswordcore::db`). This module is what the window adds: the list's scope, the search, the
//! letter sections.

use azul_pim::search::{fold, Query};

pub use azpasswordcore::model::*;

/// Which items the list shows.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    All,
    Favorites,
    Kind(Kind),
    Tag(String),
    /// Logins with a one-time code.
    OneTimeCodes,
}

impl Scope {
    /// Whether `item` is in the scope.
    #[must_use]
    pub fn holds(&self, item: &Item) -> bool {
        match self {
            Scope::All => true,
            Scope::Favorites => item.favorite,
            Scope::Kind(k) => item.kind == *k,
            Scope::Tag(t) => item.tags.iter().any(|x| x.eq_ignore_ascii_case(t)),
            Scope::OneTimeCodes => !item.totp.trim().is_empty(),
        }
    }

    /// The list's heading, in the language of the layout pass.
    #[must_use]
    pub fn title(&self) -> String {
        match self {
            Scope::All => azul_appkit::l10n::t("azpasswordmanager-scope-all"),
            Scope::Favorites => azul_appkit::l10n::t("azpasswordmanager-scope-favourites"),
            Scope::Kind(k) => crate::l10n::kinds(*k),
            Scope::Tag(t) => format!("#{t}"),
            Scope::OneTimeCodes => azul_appkit::l10n::t("azpasswordmanager-scope-codes"),
        }
    }
}

/// The key the list sorts by: the folded title, then the user name.
fn sort_key(item: &Item) -> (String, String) {
    (fold(item.title.trim()), fold(item.username.trim()))
}

/// The indices of the items in `scope` that match `query` (every word, diacritics folded), by
/// title.
#[must_use]
pub fn view(vault: &Vault, scope: &Scope, query: &str) -> Vec<usize> {
    let query = Query::parse(query);
    let mut indices: Vec<usize> = vault
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| scope.holds(item))
        .filter(|(_, item)| query.is_empty() || query.matches_folded(&item.search_text()))
        .map(|(i, _)| i)
        .collect();
    indices.sort_by_cached_key(|&i| sort_key(&vault.items[i]));
    indices
}

/// The list's letter sections: `(letter, indices)` in the order of `indices` (sorted by title);
/// a title starting with a digit or a sign goes under `#`.
#[must_use]
pub fn sections(vault: &Vault, indices: &[usize]) -> Vec<(char, Vec<usize>)> {
    let mut out: Vec<(char, Vec<usize>)> = Vec::new();
    for &i in indices {
        let letter = fold(vault.items[i].title.trim())
            .chars()
            .next()
            .filter(char::is_ascii_alphabetic)
            .map_or('#', |c| c.to_ascii_uppercase());
        match out.last_mut() {
            Some((l, members)) if *l == letter => members.push(i),
            _ => out.push((letter, vec![i])),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(title: &str, user: &str, password: &str) -> Item {
        let mut item = Item::new(Kind::Login, title, 100);
        item.username = user.to_string();
        item.password = password.to_string();
        item
    }

    fn sample() -> Vault {
        let mut v = Vault::new("Personal", 100);
        let mut a = login("CodeHost (example)", "dev@example.org", "q7#Rt!vW2m");
        a.urls.push("https://code.example.org/login".to_string());
        a.tags = vec!["dev".to_string(), "work".to_string()];
        a.favorite = true;
        let mut b = login("Müller Bank", "anna", "hunter2");
        b.tags = vec!["Home".to_string()];
        let mut c = Item::new(Kind::Card, "Bank (card)", 100);
        c.card.number = "4242 4242 4242 4242".to_string();
        c.card.expiry = "09/2028".to_string();
        let mut d = Item::new(Kind::Note, "2FA recovery", 100);
        d.notes = "\n  Recovery codes for CodeHost\nabc-def".to_string();
        v.items = vec![a, b, c, d];
        v
    }

    #[test]
    fn search_finds_title_user_website_tag_and_notes_with_diacritics_folded() {
        let v = sample();
        let titles = |q: &str| -> Vec<String> {
            view(&v, &Scope::All, q)
                .into_iter()
                .map(|i| v.items[i].title.clone())
                .collect()
        };
        assert_eq!(titles("muller"), vec!["Müller Bank"]);
        assert_eq!(titles("code.example"), vec!["CodeHost (example)"]);
        assert_eq!(titles("#work"), vec!["CodeHost (example)"]);
        assert_eq!(titles("recovery codes"), vec!["2FA recovery"]);
        assert!(titles("hunter2").is_empty(), "a password is never searched");
        assert!(titles("4242").is_empty(), "a card number is never searched");
        assert_eq!(titles("").len(), 4);
    }

    #[test]
    fn scopes_filter_by_favourite_kind_tag_and_one_time_code() {
        let mut v = sample();
        v.items[1].totp = "JBSWY3DPEHPK3PXP".to_string();
        assert_eq!(view(&v, &Scope::Favorites, "").len(), 1);
        assert_eq!(view(&v, &Scope::Kind(Kind::Card), "").len(), 1);
        assert_eq!(view(&v, &Scope::Tag("home".to_string()), "").len(), 1);
        assert_eq!(view(&v, &Scope::OneTimeCodes, "").len(), 1);
    }

    #[test]
    fn the_list_is_sorted_by_title_in_letter_sections() {
        let v = sample();
        let all = view(&v, &Scope::All, "");
        let titles: Vec<&str> = all.iter().map(|&i| v.items[i].title.as_str()).collect();
        assert_eq!(
            titles,
            vec![
                "2FA recovery",
                "Bank (card)",
                "CodeHost (example)",
                "Müller Bank"
            ]
        );
        let letters: Vec<char> = sections(&v, &all).into_iter().map(|(l, _)| l).collect();
        assert_eq!(letters, vec!['#', 'B', 'C', 'M']);
    }
}
