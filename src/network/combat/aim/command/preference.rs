//! An explicit attack is still assigned during the weapon pass. A nearby
//! but ineligible body blocks fallback searches for that pass. The following
//! movement pass clears the order and may advance the queue.
use super::*;
use crate::network::world::UnitOrderTarget;

#[derive(Clone, Copy)]
pub(super) enum Preference {
    Active(Sight),
    Blocked(Target),
    Removed(Option<Target>),
}

impl Preference {
    pub(super) fn at_search(
        world: &DynamicWorld,
        order: &UnitOrder,
        attack: Option<Sight>,
        tracking: &mut Tracking,
    ) -> Option<Self> {
        let previous = tracking.ordered.take();
        if let Some(live) = attack {
            tracking.ordered = Some((live.lock, live.target));
            return Some(Self::Active(live));
        }

        let gone = order.target_kind == UnitOrderTarget::RETIRED_BUILDING;
        let hit = if gone {
            ProjectileHit::Building(order.target_id)
        } else {
            Sight::ordered_hit(world, order)?
        };
        if !gone {
            if let Some(body) = targeting::registered_target(world, hit) {
                return Some(Self::Blocked(body));
            }
        }
        // Never use targetPos for a missing body. It may still name an
        // earlier waypoint or a reachable edge of a multi-tile structure.
        let last = previous.filter(|(lock, _)| lock.hit == hit).map(|(_, t)| t);
        Some(Self::Removed(last))
    }

    pub(super) fn near(self, at: Point, range: f32) -> bool {
        let target = match self {
            Self::Active(sight) => sight.target,
            Self::Blocked(t) | Self::Removed(Some(t)) => t,
            Self::Removed(None) => return false,
        };
        target.within(at, range + 3.)
    }

    pub(super) fn choose(self, air: bool, ground: bool) -> Option<Sight> {
        match self {
            Self::Active(sight) if sight.target.matches(air, ground) => Some(sight),
            _ => None,
        }
    }
}
