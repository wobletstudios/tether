# Moving the other repos to tether (not now)

1. **Prove tether on AnimeExpeditions.** It is the test case. Work there only on a local branch, to check that tether works well, and do nothing else in that repo.
2. **Move `litmus`, `luau-crate` and `ecs-td` to tether**, once it works verifiably well on AnimeExpeditions.

CI (`.github/workflows/ci.yml`) runs on every pull request and every push to `main`.

With the tether bump to every repo, each repo gets the same merge defaults: squash merges, and branches deleted automatically once merged. A pull request opts out when its history matters, such as a large feature whose commits are worth keeping.

Revisit when tether works verifiably well on AnimeExpeditions.
