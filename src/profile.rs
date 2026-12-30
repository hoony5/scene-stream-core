//! FS-30: opt-in, bounded phase timing. No input or result body retained.
use crate::{advice::Advisor, intent::Router};
use serde_json::{Value, json};
use std::time::Instant;

#[derive(Clone, Copy, Debug)]
#[repr(usize)]
pub(crate) enum Stage {
    Input,
    Scope,
    Diff,
    Persist,
    Observe,
    Intent,
    Route,
    Model,
    Bind,
    Execute,
    Verify,
    Total,
}
impl Stage {
    const ALL: [Self; 12] = [
        Self::Input,
        Self::Scope,
        Self::Diff,
        Self::Persist,
        Self::Observe,
        Self::Intent,
        Self::Route,
        Self::Model,
        Self::Bind,
        Self::Execute,
        Self::Verify,
        Self::Total,
    ];
    fn name(self) -> &'static str {
        match self {
            Self::Input => "input_parse",
            Self::Scope => "scope_validate",
            Self::Diff => "diff_commit",
            Self::Persist => "persistence_submit",
            Self::Observe => "observation",
            Self::Intent => "deterministic_intent",
            Self::Route => "command_route_inclusive",
            Self::Model => "uncertain_model",
            Self::Bind => "bind_authorize",
            Self::Execute => "execution",
            Self::Verify => "postcondition_verify",
            Self::Total => "service_total",
        }
    }
    fn budget_ns(self) -> u64 {
        match self {
            Self::Input | Self::Scope | Self::Intent | Self::Bind => 1_000_000,
            Self::Diff | Self::Persist | Self::Observe => 8_333_333,
            Self::Model => 500_000_000,
            Self::Execute | Self::Verify => 300_000_000,
            Self::Total | Self::Route => 300_000_000,
        }
    }
}
#[derive(Clone)]
struct Histogram {
    buckets: [u64; 64],
    count: u64,
    sum: u64,
    max: u64,
    missed: u64,
    over60: u64,
    over120: u64,
}
impl Default for Histogram {
    fn default() -> Self {
        Self {
            buckets: [0; 64],
            count: 0,
            sum: 0,
            max: 0,
            missed: 0,
            over60: 0,
            over120: 0,
        }
    }
}
impl Histogram {
    fn add(&mut self, ns: u64, budget: u64) {
        let i = (63 - ns.max(1).leading_zeros()) as usize;
        self.buckets[i] = self.buckets[i].saturating_add(1);
        self.count = self.count.saturating_add(1);
        self.sum = self.sum.saturating_add(ns);
        self.max = self.max.max(ns);
        self.missed = self.missed.saturating_add(u64::from(ns > budget));
        self.over60 = self.over60.saturating_add(u64::from(ns > 16_666_666));
        self.over120 = self.over120.saturating_add(u64::from(ns > 8_333_333));
    }
    fn quantile(&self, p: u64) -> Option<u64> {
        if self.count == 0 {
            return None;
        }
        let rank = (u128::from(self.count) * u128::from(p)).div_ceil(100);
        let mut n = 0_u128;
        for (i, v) in self.buckets.iter().enumerate() {
            n += u128::from(*v);
            if n >= rank {
                let upper = if i == 63 {
                    u64::MAX
                } else {
                    (1_u64 << (i + 1)) - 1
                };
                return Some(upper.min(self.max));
            }
        }
        None
    }
    fn report(&self, stage: Stage) -> Value {
        json!({"count":self.count,"sum_ns":self.sum,"max_ns":self.max,
            "p50_upper_ns":self.quantile(50),"p95_upper_ns":self.quantile(95),"p99_upper_ns":self.quantile(99),
            "budget_ns":stage.budget_ns(),"budget_misses":self.missed,
            "over_60hz_budget":self.over60,"over_120hz_budget":self.over120})
    }
}
struct Data {
    stages: [Histogram; Stage::ALL.len()],
    routes: [u64; 7],
    model_attempts: u64,
    frame_service: Histogram,
}
/// Disabled by default; the only allocation is a fixed-size box on explicit enable.
#[derive(Default)]
pub struct Meter(Option<Box<Data>>);
impl Meter {
    pub fn enabled() -> Self {
        Self(Some(Box::new(Data {
            stages: std::array::from_fn(|_| Histogram::default()),
            routes: [0; 7],
            model_attempts: 0,
            frame_service: Histogram::default(),
        })))
    }
    pub(crate) fn mark(&self) -> Option<Instant> {
        self.0.as_ref().map(|_| Instant::now())
    }
    pub(crate) fn end(&mut self, stage: Stage, start: Option<Instant>) {
        if let (Some(d), Some(start)) = (&mut self.0, start) {
            let ns = start.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
            d.stages[stage as usize].add(ns, stage.budget_ns());
        }
    }
    pub(crate) fn frame(&mut self, start: Option<Instant>) {
        if let (Some(d), Some(start)) = (&mut self.0, start) {
            d.frame_service.add(
                start.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64,
                8_333_333,
            );
        }
    }
    pub(crate) fn route_result(&mut self, value: &Value) {
        if let Some(d) = &mut self.0 {
            let i = match value["state"].as_str() {
                Some("resolved") => 0,
                Some("ambiguous") => 1,
                Some("missing") => 2,
                Some("unbound") => 3,
                Some("conflict") => 4,
                Some("no_speech") => 5,
                _ => 6,
            };
            d.routes[i] = d.routes[i].saturating_add(1);
            d.model_attempts = d
                .model_attempts
                .saturating_add(value["model_calls"].as_u64().unwrap_or(0));
        }
    }
    pub fn report(&self) -> Option<Value> {
        let d = self.0.as_ref()?;
        let stages: serde_json::Map<String, Value> = Stage::ALL
            .iter()
            .map(|s| (s.name().to_owned(), d.stages[*s as usize].report(*s)))
            .collect();
        // Rank actual budget misses, not histogram rounding or nested elapsed sums.
        let mut misses: Vec<_> = Stage::ALL
            .iter()
            .copied()
            .filter(|s| !matches!(s, Stage::Total | Stage::Route))
            .map(|s| (s, &d.stages[s as usize]))
            .filter(|(_, h)| h.missed > 0)
            .collect();
        misses.sort_by(|(a, x), (b, y)| {
            (u128::from(y.missed) * u128::from(x.count))
                .cmp(&(u128::from(x.missed) * u128::from(y.count)))
                .then_with(|| y.max.cmp(&x.max))
                .then_with(|| a.name().cmp(b.name()))
        });
        let pressures: Vec<_> = misses
            .iter()
            .take(3)
            .map(|(s, h)| {
                json!({
                    "stage":s.name(),"observations":h.count,"budget_misses":h.missed,
                    "max_ns":h.max,"p95_upper_ns":h.quantile(95),"budget_ns":s.budget_ns()
                })
            })
            .collect();
        Some(
            json!({"schema":"scene.phase.v1","stages":stages,"frame_service":d.frame_service.report(Stage::Diff),
            "routes":{"resolved":d.routes[0],"ambiguous":d.routes[1],"missing":d.routes[2],
            "unbound":d.routes[3],"conflict":d.routes[4],"no_speech":d.routes[5],"other":d.routes[6]},
            "advisory_attempts":d.model_attempts,"inclusive":true,
            "meter_payload_bytes":std::mem::size_of::<Data>(),"budget_pressure":pressures}),
        )
    }
}
/// The same guarded router is used by the semantic CLI and production runtime.
pub fn route(
    router: &Router,
    advisor: Option<&mut Advisor>,
    text: &str,
    id: u64,
    meter: &mut Meter,
) -> Value {
    route_context(router, advisor, text, id, meter, None)
}
pub(crate) fn route_context(
    router: &Router,
    advisor: Option<&mut Advisor>,
    text: &str,
    id: u64,
    meter: &mut Meter,
    reference: Option<u64>,
) -> Value {
    let at = meter.mark();
    let value = router.resolve_context(text, id, reference);
    meter.end(Stage::Intent, at);
    advise_value(advisor, text, value, meter)
}
pub(crate) fn advise_value(
    advisor: Option<&mut Advisor>,
    text: &str,
    value: Value,
    meter: &mut Meter,
) -> Value {
    let value = if let Some(a) = advisor {
        if value.get("work_graph").is_some() {
            let mut value = value;
            let at = meter.mark();
            a.invalidate();
            let calls = crate::work_graph::advise(&mut value["work_graph"], a);
            value["model_calls"] = json!(calls);
            if calls > 0 {
                meter.end(Stage::Model, at);
            }
            value
        } else if a.can_advise(&value) {
            let at = meter.mark();
            let value = a.advise(text, value);
            if value["model_calls"].as_u64().unwrap_or(0) > 0 {
                meter.end(Stage::Model, at);
            }
            value
        } else {
            a.invalidate();
            value
        }
    } else {
        value
    };
    meter.route_result(&value);
    value
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn histogram_bounds_and_budget() {
        let mut h = Histogram::default();
        assert_eq!(h.quantile(95), None);
        for ns in [0, 3, 5, 100, 10_000_000] {
            h.add(ns, 100);
        }
        assert_eq!(h.count, 5);
        assert_eq!(h.missed, 1);
        assert_eq!(h.over60, 0);
        assert_eq!(h.over120, 1);
        assert_eq!(h.quantile(50), Some(7));
        assert_eq!(h.quantile(95), Some(10_000_000));
        assert_eq!(h.sum, 10_000_108);
        let mut m = Meter::default();
        let at = m.mark();
        m.end(Stage::Total, at);
        assert!(m.report().is_none());
    }
    #[test]
    fn explicit_states_never_enter_model() {
        let router = Router::parse(&json!([{"command":"x","pattern":"go"}])).unwrap();
        let mut meter = Meter::enabled();
        let mut advisor = Advisor::new("/definitely/not/a/model-worker".into());
        for (i, text) in ["go", "missing", "\n"].into_iter().enumerate() {
            assert_eq!(
                route(&router, Some(&mut advisor), text, i as u64, &mut meter)["model_calls"],
                0
            );
        }
        let r = meter.report().unwrap();
        assert_eq!(r["stages"]["deterministic_intent"]["count"], 3);
        assert_eq!(r["stages"]["uncertain_model"]["count"], 0);
        assert_eq!(r["routes"]["resolved"], 1);
        assert_eq!(r["routes"]["missing"], 1);
        assert_eq!(r["routes"]["conflict"], 1);
    }
}
