// SPDX-License-Identifier: LGPL-2.0-or-later
use std::{
    collections::BTreeMap,
    ffi::OsString,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

pub enum Jobs {
    Auto,
    Limit(usize),
}

impl Jobs {
    pub fn parse(arg: Option<OsString>) -> crate::Result<Self> {
        match arg.as_deref().and_then(|s| s.to_str()) {
            Some("auto") => Ok(Self::Auto),
            value => value
                .and_then(|s| s.parse().ok())
                .filter(|&n| n > 0)
                .map(Self::Limit)
                .ok_or_else(|| "expected a positive integer or auto after --jobs".into()),
        }
    }

    pub fn plan(self, jobs: &[crate::Job], force_serial: Option<bool>) -> Plan {
        if matches!(self, Self::Limit(1)) {
            return Plan {
                workers: 1,
                force_serial,
                order: Vec::new(),
            };
        }
        let cpus = thread::available_parallelism().map_or(1, usize::from);
        self.for_cpus(jobs.len(), force_serial, cpus, |i| {
            jobs[i].input.metadata().map_or(0, |m| m.len())
        })
    }

    fn for_cpus(
        self,
        files: usize,
        force_serial: Option<bool>,
        cpus: usize,
        size: impl Fn(usize) -> u64,
    ) -> Plan {
        // A parallel encoder uses the calling thread and three helpers.
        let parallel_slots = cpus / 4;
        let mut order = Vec::new();
        let limit = match self {
            Self::Limit(n) => n.min(cpus),
            Self::Auto if force_serial == Some(false) => parallel_slots.max(1),
            Self::Auto
                if force_serial.is_none() && parallel_slots > 0 && files > parallel_slots =>
            {
                // A file larger than a four-thread slot's share would keep a
                // single core busy after most other workers had run dry.
                // Sizes are scheduling hints only. Report open errors per job.
                let sizes: Vec<_> = (0..files).map(size).collect();
                let total: u128 = sizes.iter().map(|&n| u128::from(n)).sum();
                let largest = u128::from(*sizes.iter().max().unwrap());
                if largest * parallel_slots as u128 > total {
                    order = (0..files).collect();
                    order.sort_unstable_by_key(|&i| (std::cmp::Reverse(sizes[i]), i));
                    parallel_slots
                } else {
                    cpus
                }
            }
            Self::Auto => cpus,
        };
        let workers = limit.min(files);
        Plan {
            workers,
            force_serial: force_serial.or((workers > parallel_slots).then_some(true)),
            order,
        }
    }
}

pub struct Plan {
    pub workers: usize,
    pub force_serial: Option<bool>,
    order: Vec<usize>,
}

// A slow file must not stall assignment to other workers. Buffer only completed
// reports until all preceding inputs have been reported. Audio stays in files.
pub fn run<T: Send>(
    plan: &Plan,
    count: usize,
    encode: impl Fn(usize) -> T + Sync,
    mut report: impl FnMut(usize, T) + Send,
) {
    if plan.workers == 1 {
        for i in 0..count {
            report(i, encode(i));
        }
        return;
    }
    let next = AtomicUsize::new(0);
    let output = Mutex::new((0, BTreeMap::new(), report));
    let work = || loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        if i >= count {
            break;
        }
        let i = plan.order.get(i).copied().unwrap_or(i);
        let result = encode(i);
        let mut state = output.lock().unwrap();
        let (first, waiting, report) = &mut *state;
        waiting.insert(i, result);
        while let Some(done) = waiting.remove(first) {
            report(*first, done);
            *first += 1;
        }
    };
    thread::scope(|scope| {
        for _ in 1..plan.workers {
            // If OS thread resources are tight, finish with the workers we have.
            if thread::Builder::new().spawn_scoped(scope, work).is_err() {
                break;
            }
        }
        work();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};

    #[test]
    fn auto_shares_cpus_between_files_and_encoders() {
        for cpus in [1, 2, 4, 8, 18, 64] {
            for files in [1, 2, 4, 12, 100] {
                let plan = Jobs::Auto.for_cpus(files, None, cpus, |_| 100);
                assert_eq!(plan.workers, files.min(cpus));
                let per_file = if plan.force_serial == Some(true) {
                    1
                } else {
                    4
                };
                assert!(plan.workers * per_file <= cpus);
                for serial in [true, false] {
                    let forced = Jobs::Auto.for_cpus(files, Some(serial), cpus, |_| unreachable!());
                    let limit = if serial { cpus } else { (cpus / 4).max(1) };
                    assert_eq!(forced.workers, files.min(limit));
                    assert_eq!(forced.force_serial, Some(serial));
                }
            }
        }
        let plan = Jobs::Limit(3).for_cpus(10, None, 8, |_| unreachable!());
        assert_eq!(plan.workers, 3);
        assert_eq!(plan.force_serial, Some(true));
    }

    #[test]
    fn dominant_input_gets_an_early_start_but_reports_in_order() {
        let sizes = [1, 10, 0, 100, 10];
        let plan = Jobs::Auto.for_cpus(sizes.len(), None, 8, |i| sizes[i]);
        assert_eq!(plan.workers, 2);
        assert_eq!(plan.force_serial, None);
        assert_eq!(plan.order, [3, 1, 4, 0, 2]);
        let mut results = Vec::new();
        run(
            &plan,
            sizes.len(),
            |i| sizes[i],
            |i, size| {
                assert_eq!(i, results.len());
                results.push(size);
            },
        );
        assert_eq!(results, sizes);
    }

    #[test]
    fn slow_first_input_does_not_block_the_queue() {
        let plan = Jobs::Limit(2).for_cpus(7, Some(true), 2, |_| unreachable!());
        let (tx, rx) = mpsc::channel();
        let receiver = Mutex::new(rx);
        let mut results = Vec::new();
        run(
            &plan,
            7,
            |i| {
                if i == 0 {
                    receiver
                        .lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(10))
                        .unwrap();
                } else if i == 6 {
                    tx.send(()).unwrap();
                }
                i
            },
            |i, value| {
                assert_eq!(i, value);
                results.push(value);
            },
        );
        assert_eq!(results, [0, 1, 2, 3, 4, 5, 6]);
    }
}
