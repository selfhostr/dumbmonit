# Governance

DumbMonit is a small open source project with a benevolent-dictator model: one
lead maintainer has the final say, and everyone is welcome to propose, discuss
and contribute.

## Roles

- **Maintainer.** Reviews and merges pull requests, triages issues, cuts
  releases, handles security reports (see [SECURITY.md](SECURITY.md)) and owns
  the repository, the container registry and the documentation hosting.
  Today this is [@laupernoe](https://github.com/laupernoe), who also holds the
  administrator rights on the GitHub repository.
- **Collaborators.** Regular contributors who were given write access to the
  repository. They review and merge pull requests (never their own without a
  review or a green CI), triage issues, and take part in design discussions.
  Today this is [@Theroxat](https://github.com/Theroxat), who has contributed
  regularly since the project's early weeks. Collaborators do not have
  administrator rights: the branch rulesets, release tags, secrets and
  hosting accounts below stay with the lead maintainer.
- **Contributors.** Anyone who opens an issue, sends a pull request, improves
  the documentation or adds a device profile or integration. See
  [CONTRIBUTING.md](CONTRIBUTING.md).
- **Translators.** Translate the web UI and the documentation by pull
  request (see [CONTRIBUTING.md](CONTRIBUTING.md#translating-dumbmonit)).

## How decisions are made

- Small changes: a pull request, reviewed by the maintainer or a collaborator.
  `main` and `dev` are protected by rulesets: changes arrive by pull request
  with the required CI checks green.
- Larger changes (new component, API change, new dependency, anything touching
  authentication or secrets): open an issue first and discuss it there. The
  maintainer decides after the discussion and explains the decision in the
  issue.
- The project follows its [Code of Conduct](CODE_OF_CONDUCT.md).
- What shipped is in the [changelog](../CHANGELOG.md) and the
  [release notes](https://github.com/selfhostr/dumbmonit/releases); ideas and
  bugs live in the [issue tracker](https://github.com/selfhostr/dumbmonit/issues).

## What DumbMonit does not intend to do

- Become a log, trace or APM platform: it monitors devices and services.
- Offer a paid edition or a hosted service: it stays 100 % open source.
- Send telemetry about your instance anywhere.
- Target fleets of thousands of devices: it is built for homelabs, small teams
  and MSPs, on one container.

## Becoming a maintainer

There is no fixed ladder. A contributor who has sent several substantial,
well-tested pull requests, reviews others' work constructively, follows the
security and licence rules of the project, and wants to take on the
responsibility can ask the current maintainer, who grants repository access
and invites them to the maintainer role. A new maintainer's access is limited
at first to what the work needs.

## Continuity

The project can continue within a week if the lead maintainer becomes
unavailable. [@Theroxat](https://github.com/Theroxat) holds the access needed
to do so:

- **Repository:** collaborator with write access today (review, merge, issues,
  pull requests), and designated
  [GitHub account successor](https://docs.github.com/en/account-and-profile/setting-up-and-managing-your-personal-account-on-github/managing-access-to-your-personal-repositories/maintaining-ownership-continuity-of-your-personal-accounts-repositories)
  of the lead maintainer, which transfers ownership of the repository, its
  settings, rulesets, secrets and security advisories.
- **Container registry (GHCR):** the `dumbmonit` and `dumbmonit-agent`
  packages inherit their access from the repository.
- **Releases:** they are built and signed by GitHub Actions (keyless Sigstore
  signing through the workflow's OIDC identity), so no personal key is needed
  to publish a release; release tags are pushed by repository administrators.
- **Documentation:** maintainer of the documentation site, <https://dumbmonit.selfhostr.io/docs/>.
- **Domain names:** access to the DNS of `dumbmonit.selfhostr.io`.

The source code is MIT licensed and can be forked by anyone if the
project stops.
