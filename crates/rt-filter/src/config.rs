use crate::FilterChain;
use crate::accela::{Accela, AccelaConfig};
use crate::deadzone::{Deadzone, DeadzoneConfig};
use crate::ewma::{Ewma, EwmaConfig};
use crate::one_euro::{OneEuro, OneEuroConfig};
use rt_core::Filter;
use serde::{Deserialize, Serialize};

/// Serializable description of a filter, tagged by `type` in TOML/JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FilterConfig {
    Ewma(EwmaConfig),
    OneEuro(OneEuroConfig),
    Accela(AccelaConfig),
    Deadzone(DeadzoneConfig),
    /// Filters applied in order.
    Chain {
        filters: Vec<FilterConfig>,
    },
}

/// Builds the filter described by `config`.
pub fn build(config: &FilterConfig) -> Box<dyn Filter> {
    match config {
        FilterConfig::Ewma(c) => Box::new(Ewma::new(*c)),
        FilterConfig::OneEuro(c) => Box::new(OneEuro::new(*c)),
        FilterConfig::Accela(c) => Box::new(Accela::new(*c)),
        FilterConfig::Deadzone(c) => Box::new(Deadzone::new(*c)),
        FilterConfig::Chain { filters } => {
            Box::new(FilterChain(filters.iter().map(build).collect()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rt_core::Pose;

    #[test]
    fn build_all_variants() {
        let configs = [
            FilterConfig::Ewma(EwmaConfig::default()),
            FilterConfig::OneEuro(OneEuroConfig::default()),
            FilterConfig::Accela(AccelaConfig::default()),
            FilterConfig::Deadzone(DeadzoneConfig::default()),
            FilterConfig::Chain {
                filters: vec![FilterConfig::Deadzone(DeadzoneConfig::default())],
            },
        ];
        for c in &configs {
            let mut f = build(c);
            let p = Pose::new(1.0, 2.0, 3.0, 4.0, 5.0, 6.0);
            assert_eq!(f.filter(&p, 0.01), p);
        }
    }

    #[test]
    fn chain_applies_in_order() {
        let mut chain = FilterChain(vec![
            build(&FilterConfig::Deadzone(DeadzoneConfig {
                rot: 0.0,
                pos: 0.0,
            })),
            build(&FilterConfig::Ewma(EwmaConfig {
                alpha_rot: 1.0,
                alpha_pos: 1.0,
            })),
        ]);
        chain.filter(&Pose::ZERO, 0.01);
        let out = chain.filter(&Pose::new(3.0, 0.0, 0.0, 0.0, 0.0, 0.0), 0.01);
        assert!((out.yaw() - 3.0).abs() < 1e-9);
    }

    #[test]
    fn toml_tagged_config() {
        let toml_src = r#"
type = "chain"
filters = [
  { type = "accela", rot = { smoothing = 2.0, deadzone = 0.05 } },
  { type = "one_euro", rot = { min_cutoff = 0.5 } },
]
"#;
        let cfg: FilterConfig = toml::from_str(toml_src).unwrap();
        match &cfg {
            FilterConfig::Chain { filters } => {
                assert_eq!(filters.len(), 2);
                assert_eq!(
                    filters[0],
                    FilterConfig::Accela(AccelaConfig {
                        rot: crate::AccelaAxisConfig {
                            smoothing: 2.0,
                            deadzone: 0.05
                        },
                        pos: Default::default(),
                    })
                );
            }
            other => panic!("unexpected {other:?}"),
        }
        let mut f = build(&cfg);
        let p = Pose::new(1.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        f.filter(&Pose::ZERO, 0.01);
        f.filter(&p, 0.01);
    }
}
