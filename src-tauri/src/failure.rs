use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Failure {
    Unreachable,
    Closed,
    Auth,
    Rejected,
    Timeout,
    Tls,
    Origin,
}

impl Failure {
    const ALL: [Failure; 7] = [
        Failure::Unreachable,
        Failure::Closed,
        Failure::Auth,
        Failure::Rejected,
        Failure::Timeout,
        Failure::Tls,
        Failure::Origin,
    ];

    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "BTreeMap<Failure, usize>", from = "BTreeMap<Failure, usize>")]
pub struct Failures([usize; Failure::ALL.len()]);

impl Failures {
    pub fn record(&mut self, failure: Failure) {
        self.0[failure.index()] += 1;
    }
}

impl From<Failures> for BTreeMap<Failure, usize> {
    fn from(failures: Failures) -> Self {
        Failure::ALL
            .iter()
            .filter(|failure| failures.0[failure.index()] > 0)
            .map(|failure| (*failure, failures.0[failure.index()]))
            .collect()
    }
}

impl From<BTreeMap<Failure, usize>> for Failures {
    fn from(counts: BTreeMap<Failure, usize>) -> Self {
        let mut failures = Self::default();
        for (failure, count) in counts {
            failures.0[failure.index()] = count;
        }
        failures
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_only_reasons_that_happened() {
        let mut failures = Failures::default();
        failures.record(Failure::Timeout);
        failures.record(Failure::Timeout);
        failures.record(Failure::Auth);
        assert_eq!(
            serde_json::to_value(failures).unwrap(),
            serde_json::json!({"auth": 1, "timeout": 2})
        );
        assert_eq!(
            serde_json::to_value(Failures::default()).unwrap(),
            serde_json::json!({})
        );
    }

    #[test]
    fn round_trips_through_json() {
        let mut failures = Failures::default();
        failures.record(Failure::Closed);
        failures.record(Failure::Origin);
        let json = serde_json::to_string(&failures).unwrap();
        assert_eq!(serde_json::from_str::<Failures>(&json).unwrap(), failures);
    }
}
