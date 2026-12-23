use super::*;

#[test]
fn ordinary_note_miss_deadline_is_inclusive_at_150ms_after_beat() {
    let chart = super::tests::note_chart();
    let deadline = chart.notes[0].t + 0.15;
    let just_before = f32::from_bits(deadline.to_bits() - 1);
    let mut game = Game::new(&chart, Mods::default(), 0.);

    game.tick(&chart, just_before, [None; 2], V::ZERO);
    assert_eq!(game.score.missed, 0);
    assert!(game.feedback.is_empty());

    game.tick(&chart, deadline, [None; 2], V::ZERO);
    assert_eq!(game.score.missed, 1);
    assert_eq!(game.feedback.len(), 1);
    assert_eq!(game.feedback[0].fault, 4);
    assert!((game.feedback[0].timing - 0.15).abs() < 1e-6);
}

#[test]
fn simultaneous_contact_energy_is_batched_before_clamping() {
    let events = [(Kind::Tap, 0), (Kind::Tap, 0), (Kind::Tap, 1)];
    let permutations = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];

    for order in permutations {
        let mut score = Score {
            energy: 0.995,
            ..Score::default()
        };
        for index in order {
            score.contact(events[index].0, events[index].1);
        }
        score.finish_energy(Mods::default(), false, 0.);

        assert!((score.energy - 0.915).abs() < 1e-6, "order {order:?}");
        assert!(!score.depleted, "order {order:?}");
    }
}

#[test]
fn wall_drain_that_depletes_energy_precedes_same_frame_recharge() {
    let mut score = Score {
        energy: 0.005,
        ..Score::default()
    };
    score.contact(Kind::Tap, 0);

    score.finish_energy(Mods::default(), true, 0.01);

    assert_eq!(score.energy, 0.);
    assert!(score.depleted);
}
