//! The show rotation: props and scenes take turns from a seeded deck.
use crate::behavior::unit_random;
use crate::prop::PropKind;

/// A show that takes a turn in the rotation: a prop, the rain cloud, the door or the
/// butterfly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    Prop(PropKind),
    Rain,
    Door,
    Butterfly,
}

impl Show {
    pub const COUNT: usize = PropKind::COUNT + 3;
    pub const ALL: [Self; Self::COUNT] = [
        Self::Prop(PropKind::Cola),
        Self::Prop(PropKind::Magnifier),
        Self::Prop(PropKind::Umbrella),
        Self::Prop(PropKind::Fan),
        Self::Prop(PropKind::Handkerchief),
        Self::Prop(PropKind::Fishing),
        Self::Prop(PropKind::Cups),
        Self::Prop(PropKind::Bubbles),
        Self::Prop(PropKind::JumpRope),
        Self::Prop(PropKind::Sunbathe),
        Self::Rain,
        Self::Door,
        Self::Butterfly,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::Prop(kind) => kind as usize,
            Self::Rain => PropKind::COUNT,
            Self::Door => PropKind::COUNT + 1,
            Self::Butterfly => PropKind::COUNT + 2,
        }
    }

    pub const fn bit(self) -> u16 {
        1 << self.index()
    }

    #[cfg(test)]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Prop(kind) => kind.name(),
            Self::Rain => "rain",
            Self::Door => "door",
            Self::Butterfly => "butterfly",
        }
    }
}

/// The shows in the order they are offered. A show that plays moves behind every other;
/// one the desktop doesn't allow keeps its place, so it goes first once it fits. When
/// every show has played, the next round is shuffled, never opening with the last one.
#[derive(Clone, Copy, Debug)]
pub struct Deck {
    cards: [Show; Show::COUNT],
    len: usize,
    /// The shows dealt, as `Show::bit` flags.
    shows: u16,
    /// The shows played in this round.
    played: u16,
    random: u64,
}

impl Deck {
    pub fn new(seed: u64) -> Self {
        Self {
            cards: Show::ALL,
            len: 0,
            shows: 0,
            played: 0,
            random: seed,
        }
    }

    /// Deals the shows that have their assets, shuffled; nothing changes while they stay
    /// the same.
    pub fn deal(&mut self, shows: u16) {
        if shows == self.shows {
            return;
        }
        self.shows = shows;
        self.played = 0;
        self.len = 0;
        for show in Show::ALL {
            if shows & show.bit() != 0 {
                self.cards[self.len] = show;
                self.len += 1;
            }
        }
        self.shuffle(None);
    }

    pub fn cards(&self) -> &[Show] {
        &self.cards[..self.len]
    }

    /// Puts a show that started behind the rest, and reshuffles once all have played.
    pub fn played(&mut self, show: Show) {
        let Some(index) = self.cards().iter().position(|&card| card == show) else {
            return;
        };
        self.cards[index..self.len].rotate_left(1);
        self.played |= show.bit();
        if self.played == self.shows {
            self.played = 0;
            self.shuffle(Some(show));
        }
    }

    fn shuffle(&mut self, last: Option<Show>) {
        for i in (1..self.len).rev() {
            let j = (unit_random(&mut self.random) * (i + 1) as f64) as usize;
            self.cards.swap(i, j.min(i));
        }
        if self.len > 1 && Some(self.cards[0]) == last {
            let j = 1 + (unit_random(&mut self.random) * (self.len - 1) as f64) as usize;
            self.cards.swap(0, j.min(self.len - 1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> u16 {
        Show::ALL.iter().fold(0, |mask, show| mask | show.bit())
    }

    #[test]
    fn a_seeded_deal_is_reproducible_and_holds_only_the_available_shows() {
        let mut a = Deck::new(7);
        let mut b = Deck::new(7);
        a.deal(all());
        b.deal(all());
        assert_eq!(a.cards(), b.cards());
        let mut c = Deck::new(8);
        c.deal(all());
        assert_ne!(a.cards(), c.cards());
        let mut sorted: Vec<_> = a.cards().iter().map(|show| show.index()).collect();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..Show::COUNT).collect::<Vec<_>>());

        let some = Show::Rain.bit() | Show::Prop(PropKind::Cola).bit();
        let mut d = Deck::new(7);
        d.deal(some);
        assert_eq!(d.cards().len(), 2);
        assert!(d.cards().contains(&Show::Rain));
        // Dealing the same shows again keeps the order and the round.
        let order = d.cards().to_vec();
        d.played(order[0]);
        let after = d.cards().to_vec();
        d.deal(some);
        assert_eq!(d.cards(), after);
    }

    #[test]
    fn played_shows_go_last_and_a_finished_round_is_reshuffled() {
        let mut deck = Deck::new(3);
        deck.deal(all());
        let first = deck.cards().to_vec();
        // A show from the middle plays; the ones before it keep their places.
        deck.played(first[4]);
        assert_eq!(&deck.cards()[..4], &first[..4]);
        assert_eq!(deck.cards()[Show::COUNT - 1], first[4]);
        let mut rounds = Vec::new();
        for round in 0..40 {
            let mut order = Vec::new();
            for _ in 0..Show::COUNT - usize::from(round == 0) {
                let show = deck.cards()[0];
                order.push(show);
                deck.played(show);
            }
            if round > 0 {
                // A round never opens with the show that closed the one before.
                let last: &Vec<Show> = rounds.last().unwrap();
                assert_ne!(order[0], *last.last().unwrap());
            }
            let mut seen: Vec<_> = order.iter().map(|show| show.index()).collect();
            seen.sort_unstable();
            seen.dedup();
            assert_eq!(seen.len(), order.len());
            rounds.push(order);
        }
        assert!(rounds.windows(2).any(|pair| pair[0] != pair[1]));
    }
}
