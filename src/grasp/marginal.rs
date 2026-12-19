use rand::{RngExt, rngs::SmallRng};

/// Decisões que podem usar o critério marginal sorteado do OrienteeringProblem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum CriterionSite {
    Construction,
    LocalInsert,
    LocalExchange,
    Perturbation,
    RelinkInsert,
    RelinkRemove,
    Repair,
    Reconstruction,
    Parents,
    Survivors,
    Elite,
    Tabu,
}

impl CriterionSite {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Construction => "construction",
            Self::LocalInsert => "local-insert",
            Self::LocalExchange => "local-exchange",
            Self::Perturbation => "perturbation",
            Self::RelinkInsert => "relink-insert",
            Self::RelinkRemove => "relink-remove",
            Self::Repair => "repair",
            Self::Reconstruction => "reconstruction",
            Self::Parents => "parents",
            Self::Survivors => "survivors",
            Self::Elite => "elite",
            Self::Tabu => "tabu",
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct MarginalSites(u16);

impl MarginalSites {
    pub(super) const EMPTY: Self = Self(0);

    pub(super) fn contains(self, site: CriterionSite) -> bool {
        self.0 & (1 << site as u8) != 0
    }

    pub(super) fn insert(&mut self, site: CriterionSite) {
        self.0 |= 1 << site as u8;
    }
}

#[derive(Clone, Copy)]
pub(super) enum Criterion {
    Original,
    Envy,
    Wise,
}

impl Criterion {
    pub(super) fn draw(rng: &mut SmallRng) -> Self {
        match rng.random_range(0..4) {
            0 | 1 => Self::Original,
            2 => Self::Envy,
            _ => Self::Wise,
        }
    }

    pub(super) fn is_original(self) -> bool {
        matches!(self, Self::Original)
    }

    /// Para remoções, passe perda de prêmio e economia e minimize o resultado.
    pub(super) fn rank(self, original: f64, gain: f64, delta: f64) -> f64 {
        let (gain, exponent) = match self {
            Self::Original => return original,
            Self::Envy => (gain * gain, 1),
            Self::Wise => (gain, 2),
        };
        // Mesma regra de custo zero usada no OrienteeringProblem.
        if delta > f64::EPSILON {
            gain / delta.powi(exponent)
        } else if gain > 0.0 {
            f64::INFINITY
        } else {
            0.0
        }
    }
}
