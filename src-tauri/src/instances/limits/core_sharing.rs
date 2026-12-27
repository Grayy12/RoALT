use std::collections::HashMap;

use super::cpu_layout::{best_cores, cache_domain, domains, hybrid};
use super::{Cpu, Domain, GroupCpu, KeptNodes, Lp, Machine};
use crate::model::Limits;

impl Cpu<'_> {
    pub(super) fn share(&self, i: u32, n: u32, keep_best: bool) -> Option<u64> {
        let Some(t) = self.lps else { return spread(i, n, self.cores) };
        let rest = keep_best.then(|| reserve(t)).flatten().map(|r| without(t, r));
        rest.and_then(|rest| share_on(i, n, &rest)).or_else(|| share_on(i, n, t))
    }

    pub(super) fn off_best(&self) -> Option<u64> {
        let r = reserve(self.lps?)?;
        Some(self.whole()? & !r)
    }

    fn whole(&self) -> Option<u64> {
        Some(self.lps?.iter().fold(0, |m, l| m | 1 << l.index))
    }

    pub(super) fn pin(&self, i: u32, n: u32) -> u64 {
        let Some(t) = self.lps else { return pin(i, n, self.cores) };
        let mut threads: Vec<u32> = t.iter().map(|l| l.index).collect();
        threads.sort_unstable();
        let mine = pin(i, n, threads.len() as u32);
        threads.iter().enumerate().filter(|(k, _)| mine >> k & 1 == 1).fold(0, |m, (_, &c)| m | 1 << c)
    }
}

impl GroupCpu<'_> {
    pub(super) fn picked(&self) -> Option<u64> {
        self.cpu.whole().filter(|_| self.only)
    }

    pub(super) fn all_of(&self, node: u64, keep_best: bool) -> u64 {
        let open = if keep_best { self.cpu.off_best() } else { None };
        overlap(node, open.unwrap_or(node))
    }

    pub(super) fn share_in(&self, node: u64, i: u32, n: u32, keep_best: bool) -> u64 {
        let all = self.cpu.lps.unwrap_or_default();
        let inside = without(all, !node);
        let rest = keep_best.then(|| reserve(all)).flatten().map(|best| without(&inside, best));
        rest.and_then(|rest| share_on(i, n, &rest)).or_else(|| share_on(i, n, &inside)).unwrap_or(node)
    }
}

impl<'a> From<Cpu<'a>> for Machine<'a> {
    fn from(cpu: Cpu<'a>) -> Self {
        Self {
            cores: cpu.cores,
            several_cpus: false,
            groups: vec![GroupCpu { cpu, nodes: &[], only: false }],
            group_of: HashMap::new(),
            node_of: HashMap::new(),
        }
    }
}

impl Machine<'_> {
    pub(super) fn crowd(&self, n: u32) -> u32 {
        let usable: u32 = self.groups.iter().filter(|g| g.only).map(|g| g.cpu.cores).sum();
        if usable == 0 { n } else { n.saturating_mul(self.cores).div_ceil(usable) }
    }

    pub(super) fn home(&self, pid: u32) -> Option<usize> {
        if self.groups.len() == 1 { Some(0) } else { self.group_of.get(&pid).copied() }
    }

    pub(super) fn keeping_nodes(
        mut self,
        clients: &[(String, u32, u64, Limits)],
        mains: &[String],
        kept: &mut KeptNodes,
    ) -> Self {
        kept.retain(|k| clients.iter().any(|c| (c.1, c.2) == (k.0, k.1)));
        for (g, group) in self.groups.iter().enumerate().filter(|(_, group)| group.nodes.len() > 1) {
            let (leading, alts): (Vec<_>, Vec<_>) =
                clients.iter().filter(|c| self.home(c.1) == Some(g)).partition(|c| mains.contains(&c.0));
            let open = if leading.is_empty() { None } else { group.cpu.off_best() }.unwrap_or(u64::MAX);
            let here: Vec<(u32, u64)> = alts.iter().map(|c| (c.1, c.2)).collect();
            let held: Vec<Option<usize>> = here
                .iter()
                .map(|c| {
                    let kept = kept.iter().find(|k| (k.0, k.1) == *c)?.2;
                    group.nodes.iter().position(|&node| node == kept)
                })
                .collect();
            let sizes: Vec<usize> = group.nodes.iter().map(|m| (m & open).count_ones() as usize).collect();
            kept.retain(|k| !here.contains(&(k.0, k.1)));
            for ((pid, t0), node) in here.into_iter().zip(balanced(&held, &sizes)) {
                kept.push((pid, t0, group.nodes[node]));
                self.node_of.insert(pid, group.nodes[node]);
            }
        }
        self
    }
}

pub fn spread(i: u32, n: u32, cores: u32) -> Option<u64> {
    (n.saturating_mul(2) <= cores.clamp(1, 64)).then(|| pin(i, n, cores))
}

pub(super) fn overlap(mask: u64, wanted: u64) -> u64 {
    Some(mask & wanted).filter(|&m| m != 0).unwrap_or(mask)
}

pub(super) fn pin(i: u32, n: u32, cores: u32) -> u64 {
    let cores = cores.clamp(1, 64);
    if n >= cores {
        return 1 << (i % cores);
    }
    (0..cores).filter(|c| c % n == i % n).fold(0, |m, c| m | 1 << c)
}

pub(super) fn hybrid_order(lps: &[Lp]) -> (Vec<u32>, usize) {
    let e = lps.iter().map(|l| l.class).min().unwrap_or(0);
    let mut by_index: Vec<&Lp> = lps.iter().collect();
    by_index.sort_by_key(|l| l.index);
    let mut seen = std::collections::HashSet::new();
    let mut ranked: Vec<(u8, u32)> = by_index
        .iter()
        .map(|l| {
            (
                if l.class == e {
                    0
                } else if seen.insert(l.core) {
                    1
                } else {
                    2
                },
                l.index,
            )
        })
        .collect();
    ranked.sort();
    let e_count = ranked.iter().filter(|r| r.0 == 0).count();
    (ranked.into_iter().map(|(_, i)| i).collect(), e_count)
}

pub(super) fn spread_on(i: u32, n: u32, order: &[u32], e_count: usize) -> Option<u64> {
    let two = n.saturating_mul(2) as usize;
    (two <= order.len()).then(|| {
        order
            .iter()
            .take(two.max(e_count))
            .enumerate()
            .filter(|(j, _)| *j as u32 % n == i % n)
            .fold(0, |m, (_, &c)| m | 1 << c)
    })
}

pub(super) fn emptiest(count: &[usize], sizes: &[usize]) -> usize {
    (1..sizes.len()).fold(0, |b, d| if sizes[d] * (count[b] + 1) > sizes[b] * (count[d] + 1) { d } else { b })
}

fn by_size(n: u32, sizes: &[usize]) -> Vec<usize> {
    let mut count = vec![0usize; sizes.len()];
    (0..n)
        .map(|_| {
            let least = emptiest(&count, sizes);
            count[least] += 1;
            least
        })
        .collect()
}

pub(super) fn balanced(held: &[Option<usize>], sizes: &[usize]) -> Vec<usize> {
    let mut count = vec![0usize; sizes.len()];
    for &node in held.iter().flatten() {
        count[node] += 1;
    }
    let mut nodes: Vec<usize> = held
        .iter()
        .map(|kept| {
            kept.unwrap_or_else(|| {
                let least = emptiest(&count, sizes);
                count[least] += 1;
                least
            })
        })
        .collect();
    loop {
        let to = emptiest(&count, sizes);
        let Some(last) = nodes.iter().rposition(|&from| count[from] * sizes[to] > (count[to] + 1) * sizes[from]) else {
            return nodes;
        };
        count[nodes[last]] -= 1;
        count[to] += 1;
        nodes[last] = to;
    }
}

fn llc_spread(n: u32, domains: &[Domain]) -> Option<Vec<u64>> {
    let cores = domains.iter().flat_map(|d| &d.cores);
    if n.saturating_mul(2) > cores.clone().map(|c| c.count_ones()).sum() || n as usize > cores.count() {
        return None;
    }
    let home = by_size(n, &domains.iter().map(|d| d.cores.len()).collect::<Vec<_>>());
    let mut count = vec![0usize; domains.len()];
    for &d in &home {
        count[d] += 1;
    }
    let mut placed = vec![0usize; domains.len()];
    Some(
        home.into_iter()
            .map(|d| {
                let (cores, k, j) = (&domains[d].cores, count[d], placed[d]);
                placed[d] += 1;
                let c = cores.len();
                cores[j * c / k..(j + 1) * c / k].iter().fold(0, |m, x| m | x)
            })
            .collect(),
    )
}

pub(super) fn share_on(i: u32, n: u32, lps: &[Lp]) -> Option<u64> {
    if hybrid(lps) {
        let (order, e_count) = hybrid_order(lps);
        return spread_on(i, n, &order, e_count);
    }
    let mut domains = domains(lps);
    if domains.len() < 2 {
        return round_robin(i, n, lps);
    }
    if let Some(d) = cache_domain(&domains) {
        let cache = domains.remove(d);
        domains.push(cache);
    }
    llc_spread(n, &domains)?.get(i as usize).copied()
}

fn round_robin(i: u32, n: u32, lps: &[Lp]) -> Option<u64> {
    let mut order: Vec<u32> = lps.iter().map(|l| l.index).collect();
    order.sort_unstable();
    spread_on(i, n, &order, order.len())
}

pub(super) fn reserve(lps: &[Lp]) -> Option<u64> {
    let want = (lps.len() / 4).max(2);
    let mut kept = 0u64;
    for core in best_cores(lps) {
        if kept.count_ones() as usize >= want {
            break;
        }
        kept |= core;
    }
    (lps.len() >= 3 * kept.count_ones() as usize).then_some(kept)
}

fn without(lps: &[Lp], mask: u64) -> Vec<Lp> {
    lps.iter().filter(|l| mask >> l.index & 1 == 0).copied().collect()
}
