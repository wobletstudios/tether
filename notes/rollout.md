# Moving the other repos to tether (not now)

Until step 3, tether's work lands on `main` without pull requests: there is no CI yet, and the tool is unfinished.

1. **Prove tether on AnimeExpeditions.** It is the test case. Work there only on a local branch, to check that tether works well, and do nothing else in that repo.
2. **Move `litmus`, `luau-crate` and `ecs-td` to tether**, once it works verifiably well on AnimeExpeditions.
3. **Add CI to tether.** Luau tests run with litmus (see [litmus.md](litmus.md)), and CI runs on pull requests. From then on, work goes on a branch and is merged through a pull request.

With the tether bump to every repo, each repo gets the same merge defaults: squash merges, and branches deleted automatically once merged. A pull request opts out when its history matters, such as a large feature whose commits are worth keeping.

Revisit when tether works verifiably well on AnimeExpeditions.
