// SPDX-License-Identifier: GPL-3.0-or-later
//! Where the sound can come out: every socket a card offers, and what reaching
//! one would cost.

use super::{GlobalId, Graph, Node, NodeKind, PortDirection};
use crate::route::Route;
/// One place the sound can come out of: a socket, not a sink. A card publishes
/// a node per profile-device, which can have several sockets behind it, as one
/// sink with a line out and a headphone jack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    /// The card this socket belongs to.
    pub card: GlobalId,
    /// The route's own index, which a write names.
    pub route: i32,
    /// What to call it: "Headphones", "HDMI / DisplayPort 2".
    pub description: String,
    /// The card's own ranking, kept so the caller can explain an order it did
    /// not choose.
    pub priority: i32,
    /// The sink carrying it now, `None` for a socket not in use.
    pub node: Option<GlobalId>,
    /// What has to happen to the card first, when reaching this socket means
    /// changing its whole job. `None` when it is one write away.
    pub needs: Option<ProfileSwitch>,
}

/// The profile a socket needs, and the price of selecting it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileSwitch {
    /// The card's number for it.
    pub index: i32,
    /// What to call it: "Digital Stereo (HDMI 2) Output".
    pub description: String,
    /// The sockets that stop working if this is selected, for the person to
    /// know before the sound moves. Empty when nothing is lost.
    pub loses: Vec<String>,
}

impl Graph {
    /// Every place the sound can come out of, whether or not it has a node:
    ///
    /// - a socket the card is using, which has a sink and a level;
    /// - a socket of the selected profile that the card is not using, reached
    ///   with one `Route` write;
    /// - a socket of another profile, such as the HDMI outputs of a graphics
    ///   card on `off`, reached by changing the card's profile.
    ///
    /// Sockets with nothing plugged into them are left out. Ordered by the
    /// card's own priority, then by description, so two identical cards do not
    /// swap places between readings.
    #[must_use]
    pub fn outputs(&self) -> Vec<Output> {
        let mut found: Vec<Output> = Vec::new();
        for ((card, _), socket) in &self.offered {
            if socket.direction != PortDirection::Output || !socket.available.worth_offering() {
                continue;
            }
            if !self.devices.contains_key(card) {
                continue;
            }
            let active = self.active_profile(*card);
            // In the selected profile: either being used right now, or one write
            // away. `profiles` empty means the card did not say, and the only
            // profile it can belong to is the one that is on.
            let in_profile = socket.profiles.is_empty()
                || active.is_some_and(|active| socket.profiles.contains(&active));
            let needs = if in_profile {
                None
            } else {
                match self.cheapest_profile(*card, socket) {
                    Some(switch) => Some(switch),
                    // No available profile reaches it. Offering it would be a row
                    // that cannot do what it says.
                    None => continue,
                }
            };
            found.push(Output {
                card: *card,
                route: socket.index,
                description: socket.description.clone(),
                priority: socket.priority,
                // Two sockets may share the profile-device, and the node
                // belongs to the one the card reports as active.
                node: in_profile
                    .then(|| self.node_on(*card, socket))
                    .flatten()
                    .map(|node| node.id),
                needs,
            });
        }
        found.sort_by(|left, right| {
            right
                .priority
                .cmp(&left.priority)
                .then_with(|| left.description.cmp(&right.description))
                .then_with(|| left.card.cmp(&right.card))
                .then_with(|| left.route.cmp(&right.route))
        });
        found
    }

    /// The sink carrying this socket, if the card is on this socket right now.
    fn node_on(&self, card: GlobalId, socket: &Route) -> Option<&Node> {
        let device = self.active_profile(card).map_or(socket.device, |profile| {
            self.socket_device(card, socket, profile)
        });
        let active = self.routes.get(&(card, device))?;
        if active.index != socket.index {
            return None;
        }
        self.nodes.values().find(|node| {
            node.device_id == Some(card)
                && node.card_profile_device == Some(device)
                && node.kind == NodeKind::Sink
        })
    }

    /// The least disruptive profile that reaches this socket, and what
    /// selecting it would take away: the one that loses the fewest sockets.
    /// Several profiles may reach one HDMI output, and one of them also keeps
    /// the analogue output.
    ///
    /// Inputs count, and they count most: an output-only profile of a USB
    /// microphone reaches its headphone socket and takes the microphone away.
    fn cheapest_profile(&self, card: GlobalId, socket: &Route) -> Option<ProfileSwitch> {
        let active = self.active_profile(card);
        // A socket that lists no profiles is one of the active profile alone.
        let kept_in = |other: &Route, index: i32| {
            if other.profiles.is_empty() {
                active == Some(index)
            } else {
                other.profiles.contains(&index)
            }
        };
        let in_use: Vec<&Route> = active
            .map(|active| {
                self.offered
                    .iter()
                    .filter(|((device, _), other)| {
                        *device == card
                            && other.available.worth_offering()
                            && kept_in(other, active)
                    })
                    .map(|(_, other)| other)
                    .collect()
            })
            .unwrap_or_default();
        socket
            .profiles
            .iter()
            .filter_map(|index| {
                let profile = self
                    .profiles
                    .get(&(card, *index))
                    .filter(|known| known.available.worth_offering())?;
                let lost: Vec<&&Route> = in_use
                    .iter()
                    .filter(|other| !kept_in(other, *index))
                    .collect();
                let inputs = lost
                    .iter()
                    .filter(|other| other.direction == PortDirection::Input)
                    .count();
                let switch = ProfileSwitch {
                    index: profile.index,
                    description: profile.description.clone(),
                    loses: lost.iter().map(|other| other.description.clone()).collect(),
                };
                Some((inputs, switch))
            })
            // Inputs lost count first: a microphone gone silences a call.
            .min_by(|(left_inputs, left), (right_inputs, right)| {
                left_inputs
                    .cmp(right_inputs)
                    .then_with(|| left.loses.len().cmp(&right.loses.len()))
                    .then_with(|| left.index.cmp(&right.index))
            })
            .map(|(_, switch)| switch)
    }
}
