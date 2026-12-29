# Downloads what a CI run built, and returns the run's number. Without -Run it takes the
# newest green one of staging. Anyone can open a pull request from a branch that is called
# staging too, in a copy of this repository, and CI builds that as well, so the run has to
# be about a commit that is in this repository.
param([string]$Run, [Parameter(Mandatory)][string]$To)
$ErrorActionPreference = 'Stop'
$repo = $env:GITHUB_REPOSITORY
if (!$Run) {
  $Run = gh run list --repo $repo --workflow ci.yml --branch staging --event push --status success --limit 1 --json databaseId --jq '.[0].databaseId'
}
if ($Run -notmatch '^\d+$') { throw "No CI run to test: '$Run'" }
$it = gh api "repos/$repo/actions/runs/$Run" | ConvertFrom-Json
if ($it.head_repository.full_name -ne $repo -or $it.event -notin 'push', 'workflow_dispatch' -or $it.path -notmatch '^\.github/workflows/(ci|release)\.yml(@|$)') {
  throw "Run $Run is not a build of a commit in $repo"
}
gh run download $Run --repo $repo --name residue-staging-windows --dir $To | Out-Null
if ($LASTEXITCODE) { throw "The build of run $Run can't be downloaded" }
$Run
