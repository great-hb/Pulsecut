# Working on Pulsecut

Start with the [build instructions](README.md#build-from-source). Keep changes focused and give reviewers a way to reproduce the result with the demo song or synthetic fixtures.

- Run `cargo fmt --all --check`, `cargo test --locked` and `.\build.cmd`. Use the desktop launcher in the extracted archive for a manual check.
- For changes to input, stereo rendering or timing, describe the headset, runtime, refresh rate and measurement method. Distinguish desktop simulations from live sessions.
- Keep leaderboard access read-only. Add tests with mock responses and invented identities. Keep profiles, keys, scores, replays, game assets, song libraries, personal folder names and builds out of Git.
- Update [credits](NOTICE.md) for third-party work and add its license to `licenses`. Keep screenshots free of personal data.
- For a versioned build, update Cargo.toml and Cargo.lock together. Pushing a matching v-prefixed version tag publishes the Windows archive and checksum after CI passes. Review changes before tagging.
