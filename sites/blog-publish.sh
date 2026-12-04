#!/usr/bin/env bash
# Publish blog posts without the owner's site approval (owner 2026-12-01) and WITHOUT publishing any
# other unapproved site change: the OxiScript site is rebuilt from the last release tag that the owner
# approved and deployed, and only DATA is taken from SOURCE (default main): the posts directory
# sites/blog/posts/ (Markdown and JPEG files). No code comes from SOURCE: the blog renderer
# sites/blog/blog.mjs, the templates, the other scripts, the author allow-list sites/blog/authors.json,
# the course and the wasm bundles stay exactly as approved (security review 2026-12-04, NEON-02:
# taking blog.mjs from main let an unapproved push run code in the build and change any page).
# A change to the renderer is a site change and goes out with a release tag the owner approves.
#
#   sites/blog-publish.sh <approved-tag> <out-dir> [source-ref]
#
# Builds in a temporary git worktree, runs the site checks, copies sites/dist/oxiscript to <out-dir>.
# Deploying <out-dir> is the caller's job (.github/workflows/blog-publish.yml, or the lead locally with
# the pinned wrangler). BLOG_BUILD_MODE=--pages reuses prebuilt wasm from BLOG_PKG_DIR (local only).
set -euo pipefail
TAG="${1:?usage: sites/blog-publish.sh <approved-tag> <out-dir> [source-ref]}"
OUT="${2:?out-dir}"
SRC="${3:-main}"
ROOT=$(git rev-parse --show-toplevel)
git -C "$ROOT" rev-parse --verify --quiet "$TAG^{commit}" >/dev/null || { echo "blog-publish: unknown tag $TAG" >&2; exit 2; }
WT=$(mktemp -d "${TMPDIR:-/tmp}/blogpub.XXXXXX")
cleanup() { git -C "$ROOT" worktree remove --force "$WT" 2>/dev/null || rm -rf "$WT"; }
trap cleanup EXIT
git -C "$ROOT" worktree add --quiet --detach "$WT" "$TAG"
# Only the posts come from the source ref; deletions there are deletions here.
rm -rf "$WT/sites/blog/posts"
git -C "$WT" checkout "$SRC" -- sites/blog/posts
# Guard: nothing but sites/blog/posts may differ from the approved tag, and the posts are data only.
badfile=$(git -C "$WT" ls-files -co --exclude-standard -- sites/blog/posts | grep -v -E '^sites/blog/posts/[A-Za-z0-9._-]+(/[A-Za-z0-9._-]+)?\.(md|jpg)$' || true)
[ -z "$badfile" ] || { echo "blog-publish: only .md and .jpg files are allowed in sites/blog/posts:" >&2; echo "$badfile" >&2; exit 3; }
if git -C "$WT" status --porcelain | grep -v -E '^.. "?sites/blog/posts/' | grep -q .; then
  echo "blog-publish: changes outside sites/blog/posts/:" >&2
  git -C "$WT" status --porcelain >&2
  exit 3
fi
echo "blog-publish: site of $TAG, posts of $SRC:"
git -C "$WT" status --porcelain
if [ "${BLOG_BUILD_MODE:-}" = "--pages" ]; then
  [ -n "${BLOG_PKG_DIR:-}" ] || { echo "blog-publish: --pages needs BLOG_PKG_DIR (a sites/.build with pkg_*)" >&2; exit 2; }
  ln -s "$BLOG_PKG_DIR" "$WT/sites/.build"
fi
(cd "$WT" && sites/build.sh ${BLOG_BUILD_MODE:-})
rm -rf "$OUT"; mkdir -p "$OUT"
cp -a "$WT/sites/dist/oxiscript/." "$OUT/"
echo "blog-publish: built into $OUT"
