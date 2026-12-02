---
name: pr-description
description: Generate a PR title and description. Use whenever creating or editing a PR description, including from git-publish and pr-splitter. Triggers on "write a PR description", "describe this PR", "pr description", or any context where a PR needs a title and body.
---

# PR Description

Do NOT ask the user what the description should be. Autonomously read the diff (`git diff main...HEAD`), understand the full scope of changes, and generate the title and body yourself.

## Title

The PR title. 2-5 words, short sentence fragment. (e.g., "Add Auth Agent Role")

For Nightingale (CLINOPS) work, the title must start with the ticket identifier so the Linear bot links it: `feat(CLINOPS-123): short description`. See `nightingale-ticket`.

## Body

```
## Motivation
<Two sentences on why this change exists.>

## Description
<Two sentences on the overall approach.>

## Review Suggestion
<GitHub URL links to the files & line ranges containing key business logic, and the key e2e test that proves it works. Use the format: https://github.com/<owner>/<repo>/blob/<branch>/<file>#L<start>-L<end>>
```

## Existing PRs

If the PR already exists, read its current title and body first (`gh pr view <pr-number> --json title,body`). Fix an auto-generated title (for example `Ralamo/clinops 1135 ...`, the branch name) to follow the Title rules above. Keep any body text the user wrote and change only what was asked.

## Videos and images

Attach local files with `gh pr create` or `gh pr edit` using `--attach <file>` (gh 2.99 or later, push access needed). Put the file in the body as its own paragraph with a local reference such as `![](clip.mp4)` and attach the same file; `gh` uploads it and rewrites the reference to the hosted URL. GitHub's limit is 10 MB per video on a free plan. Keep the video files out of the commit.

## Applying

Use `gh pr edit <pr-number> --title "<title>" --body "<body>"` or `gh pr create --title "<title>" --body "<body>"`. For a long or multi-line body use `--body-file <file>`.
