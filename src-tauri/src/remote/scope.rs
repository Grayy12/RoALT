use std::collections::BTreeSet;

use crate::storage::Db;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    Groups(BTreeSet<i64>),
}

impl Scope {
    pub fn of(groups: Option<Vec<i64>>) -> Self {
        groups.map_or(Self::All, |g| Self::Groups(g.into_iter().collect()))
    }

    pub fn groups(&self) -> Option<Vec<i64>> {
        match self {
            Self::All => None,
            Self::Groups(g) => Some(g.iter().copied().collect()),
        }
    }

    pub fn from_column(raw: Option<&str>) -> Self {
        raw.map_or(Self::All, |json| Self::Groups(serde_json::from_str(json).unwrap_or_default()))
    }

    pub fn to_column(&self) -> Option<String> {
        self.groups().map(|g| serde_json::json!(g).to_string())
    }

    pub fn is_tighter_than(&self, before: &Self) -> bool {
        matches!((self, before), (Self::Groups(new), Self::Groups(old)) if new.is_subset(old))
    }

    pub fn resolve(&self, db: &Db) -> Reach {
        let Self::Groups(groups) = self else { return Reach::All };
        let members = db.group_members().unwrap_or_default();
        let accounts =
            members.into_iter().filter(|(_, group)| groups.contains(group)).map(|(account, _)| account).collect();
        Reach::Some { accounts, groups: groups.clone() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reach {
    All,
    Some { accounts: BTreeSet<i64>, groups: BTreeSet<i64> },
}

impl Reach {
    pub fn limited(&self) -> bool {
        *self != Self::All
    }

    pub fn account(&self, id: i64) -> bool {
        match self {
            Self::All => true,
            Self::Some { accounts, .. } => accounts.contains(&id),
        }
    }

    pub fn group(&self, id: i64) -> bool {
        match self {
            Self::All => true,
            Self::Some { groups, .. } => groups.contains(&id),
        }
    }

    pub fn only(&self, account: Option<i64>) -> Option<Vec<i64>> {
        match (self, account) {
            (_, Some(id)) => Some(if self.account(id) { vec![id] } else { Vec::new() }),
            (Self::All, None) => None,
            (Self::Some { accounts, .. }, None) => Some(accounts.iter().copied().collect()),
        }
    }

    pub fn accounts(&self, ids: &[i64]) -> bool {
        ids.iter().all(|&id| self.account(id))
    }

    pub fn alert(&self, about: &[i64]) -> bool {
        !self.limited() || (!about.is_empty() && self.accounts(about))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(accounts: &[i64]) -> Reach {
        Reach::Some { accounts: accounts.iter().copied().collect(), groups: BTreeSet::new() }
    }

    #[test]
    fn a_damaged_limit_never_opens_every_account() {
        assert_eq!(Scope::from_column(None), Scope::All);
        assert_eq!(Scope::from_column(Some("[2,1]")), Scope::of(Some(vec![1, 2])));
        for damaged in ["", "null", "{}", "[\"a\"]", "[1"] {
            assert_eq!(Scope::from_column(Some(damaged)), Scope::Groups(BTreeSet::new()), "{damaged:?}");
        }
        for scope in [Scope::All, Scope::of(Some(vec![])), Scope::of(Some(vec![3, 1]))] {
            assert_eq!(Scope::from_column(scope.to_column().as_deref()), scope);
        }
    }

    #[test]
    fn only_fewer_groups_are_tighter() {
        let groups = |g: &[i64]| Scope::of(Some(g.to_vec()));
        assert!(groups(&[1]).is_tighter_than(&groups(&[1, 2])) && groups(&[]).is_tighter_than(&groups(&[1])));
        assert!(!groups(&[1, 3]).is_tighter_than(&groups(&[1, 2])));
        assert!(!Scope::All.is_tighter_than(&groups(&[1])) && !groups(&[1]).is_tighter_than(&Scope::All));
    }

    #[test]
    fn a_query_never_reads_past_the_limit() {
        assert_eq!((Reach::All.only(None), Reach::All.only(Some(3))), (None, Some(vec![3])));
        assert_eq!((some(&[1, 2]).only(None), some(&[1, 2]).only(Some(2))), (Some(vec![1, 2]), Some(vec![2])));
        assert_eq!((some(&[1, 2]).only(Some(3)), some(&[]).only(None)), (Some(vec![]), Some(vec![])));
    }

    #[test]
    fn a_limited_device_gets_only_alerts_that_are_all_about_its_accounts() {
        assert!(Reach::All.alert(&[]) && Reach::All.alert(&[9]));
        assert!(some(&[1, 2]).alert(&[1]) && some(&[1, 2]).alert(&[1, 2]));
        assert!(!some(&[1, 2]).alert(&[]) && !some(&[1, 2]).alert(&[1, 3]));
    }
}
