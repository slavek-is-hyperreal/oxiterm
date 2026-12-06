// The dev blog of oxiscript.slavekm.pl (stage 8.Blog, decision D-22).
// Posts: sites/blog/posts/YYYY-MM-DD-slug/{pl.md,en.md}; a post may exist in one language only.
// Photos: lower-case *.jpg files next to the post (metadata stripped, at most PHOTO_MAX bytes), shown by a line of its own
// `![alt text](name.jpg)`. They are served from /blog-media/<slug>/ and drawn inside an inline <svg> so they scale
// with the column without a stylesheet change (blog-publish ships only the posts and this file).
// Rules (owner): a post is signed by exactly one author of sites/blog/authors.json; an unsigned post or an unknown author fails the build.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { mdToHtml, esc, parseLesson } from '../course/md.mjs';

export const BLOG_DIR = path.dirname(fileURLToPath(import.meta.url));
// SITES_BLOG_DIR: test hook (sites/test/blog_onelang.mjs builds a fixture blog)
export const POSTS_DIR = process.env.SITES_BLOG_DIR || path.join(BLOG_DIR, 'posts');
export const CONFIG = JSON.parse(fs.readFileSync(path.join(BLOG_DIR, 'authors.json'), 'utf8'));
export const POST_LANGS = ['pl', 'en'];
const SLUG = /^(\d{4}-\d{2}-\d{2})-[a-z0-9]+(?:-[a-z0-9]+)*$/;
const PHOTO = /^[a-z0-9]+(?:-[a-z0-9]+)*\.jpg$/;
export const PHOTO_MAX = 400 * 1024;
const PHOTO_LINE = /^!\[([^\]\n]+)\]\(([^)\s]+)\)\s*$/;

/** Width and height of a baseline or progressive JPEG (its SOFn marker); throws on anything else. */
export function jpegSize(buf, where) {
  if (buf[0] !== 0xff || buf[1] !== 0xd8) throw new Error(`blog: ${where}: not a JPEG`);
  for (let i = 2; i + 9 < buf.length;) {
    if (buf[i] !== 0xff) throw new Error(`blog: ${where}: broken JPEG`);
    const m = buf[i + 1];
    if (m === 0xff) { i++; continue; }
    const len = buf.readUInt16BE(i + 2);
    if (m >= 0xc0 && m <= 0xcf && m !== 0xc4 && m !== 0xc8 && m !== 0xcc) return { w: buf.readUInt16BE(i + 7), h: buf.readUInt16BE(i + 5) };
    i += 2 + len;
  }
  throw new Error(`blog: ${where}: JPEG without a frame header`);
}

const validDate = (s) => {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(s);
  if (!m) return false;
  const d = new Date(Date.UTC(+m[1], +m[2] - 1, +m[3]));
  return d.getUTCFullYear() === +m[1] && d.getUTCMonth() === +m[2] - 1 && d.getUTCDate() === +m[3];
};

/** ISO time of a post: its date and optional time of day in Warsaw time, with the Warsaw offset of that day (CET/CEST). */
const warsawIso = (date, time) => {
  const guess = new Date(`${date}T${time}:00Z`);
  const name = new Intl.DateTimeFormat('en-US', { timeZone: 'Europe/Warsaw', timeZoneName: 'longOffset' }).formatToParts(guess).find((p) => p.type === 'timeZoneName').value;
  const off = name.replace('GMT', '') || '+00:00';
  return `${date}T${time}:00${off}`;
};

/** Parses and validates one post file. Throws on an unsigned post, an unknown author, a missing field or a bad date. */
export function parsePost(text, where, dirDate, config = CONFIG) {
  const { meta, body } = parseLesson(text);
  const bad = (m) => { throw new Error(`blog: ${where}: ${m}`); };
  if (!meta.author || !meta.author.trim()) bad('unsigned post: front matter has no `author`');
  if (!Object.prototype.hasOwnProperty.call(config.authors, meta.author)) bad(`unknown author ${JSON.stringify(meta.author)} (allowed: ${Object.keys(config.authors).map((a) => JSON.stringify(a)).join(', ')})`);
  for (const k of ['title', 'date', 'summary']) if (!meta[k] || !meta[k].trim()) bad(`front matter has no \`${k}\``);
  if (!validDate(meta.date)) bad(`bad date ${JSON.stringify(meta.date)} (YYYY-MM-DD)`);
  if (meta.date !== dirDate) bad(`date ${meta.date} differs from the directory date ${dirDate}`);
  // Optional `time: HH:MM` (Warsaw time): orders posts of the same day, newest first (owner 2026-12-02).
  const time = (meta.time || '').trim();
  if (time && !/^([01]\d|2[0-3]):[0-5]\d$/.test(time)) bad(`bad time ${JSON.stringify(meta.time)} (HH:MM)`);
  if (!body.trim()) bad('empty post');
  let fenced = false;
  for (const l of body.split('\n')) {
    if (/^```/.test(l)) fenced = !fenced;
    else if (!fenced && /^# /.test(l)) bad('a `# ` heading in the body (the title is the h1; start at `## `)');
  }
  const tags = (meta.tags || '').split(',').map((s) => s.trim()).filter(Boolean);
  for (const t of tags) if (!/^[a-z0-9][a-z0-9-]*$/.test(t)) bad(`bad tag ${JSON.stringify(t)}`);
  return { title: meta.title.trim(), author: meta.author, ai: !!config.authors[meta.author].ai, date: meta.date, time, summary: meta.summary.trim(), tags, body };
}

/** All posts, newest first: [{ slug, date, text: { pl?, en? } }]. */
export function loadPosts(dir = POSTS_DIR, config = CONFIG) {
  const posts = [];
  if (!fs.existsSync(dir)) return posts;
  for (const ent of fs.readdirSync(dir, { withFileTypes: true })) {
    if (!ent.isDirectory()) throw new Error(`blog: ${ent.name}: stray file in the posts directory (a post is a directory YYYY-MM-DD-slug/)`);
    const m = SLUG.exec(ent.name);
    if (!m) throw new Error(`blog: ${ent.name}: bad directory name (YYYY-MM-DD-slug, lower case)`);
    const text = {};
    const photos = {};
    for (const f of fs.readdirSync(path.join(dir, ent.name))) {
      if (PHOTO.test(f)) {
        const data = fs.readFileSync(path.join(dir, ent.name, f));
        if (data.length > PHOTO_MAX) throw new Error(`blog: ${ent.name}/${f}: ${data.length} bytes, more than ${PHOTO_MAX} (shrink it)`);
        photos[f] = { data, ...jpegSize(data, `${ent.name}/${f}`) };
        continue;
      }
      const l = /^(pl|en)\.md$/.exec(f);
      if (!l) throw new Error(`blog: ${ent.name}/${f}: only pl.md, en.md and lower-case *.jpg photos are allowed`);
      text[l[1]] = parsePost(fs.readFileSync(path.join(dir, ent.name, f), 'utf8'), `${ent.name}/${f}`, m[1], config);
    }
    if (!Object.keys(text).length) throw new Error(`blog: ${ent.name}: no pl.md or en.md`);
    const used = new Set();
    for (const [l, v] of Object.entries(text)) {
      for (const line of v.body.split('\n')) {
        const pm = PHOTO_LINE.exec(line);
        if (pm) {
          if (!photos[pm[2]]) throw new Error(`blog: ${ent.name}/${l}.md: photo ${JSON.stringify(pm[2])} is not in the post directory`);
          used.add(pm[2]);
        } else if (/!\[/.test(line) && !/`[^`]*!\[/.test(line)) throw new Error(`blog: ${ent.name}/${l}.md: an image must be a line of its own: ![alt](name.jpg)`);
      }
    }
    for (const f of Object.keys(photos)) if (!used.has(f)) throw new Error(`blog: ${ent.name}/${f}: photo not used by any language version`);
    const time = Object.values(text).map((v) => v.time).filter(Boolean).sort().pop() || '00:00';
    posts.push({ slug: ent.name, date: m[1], time, text, photos });
  }
  // Newest first: date, then the optional time of day, then the slug.
  const key = (p) => `${p.date} ${p.time} ${p.slug}`;
  return posts.sort((a, b) => (key(a) < key(b) ? 1 : -1));
}

/** The version of a post a reader of `lang` is sent to: its own language, else English, else Polish. */
export const versionOf = (post, lang) => (post.text[lang] ? lang : post.text.en ? 'en' : 'pl');

export const photoUrl = (slug, f) => `/blog-media/${slug}/${f}`;

/** Post body HTML: markdown with each `![alt](name.jpg)` line turned into a figure (an <svg> that scales to the column). */
export function bodyHtml(post, body, md, origin = '') {
  const out = [];
  let chunk = [];
  const flush = () => { if (chunk.join('').trim()) out.push(md(chunk.join('\n'))); chunk = []; };
  let fenced = false;
  for (const line of body.split('\n')) {
    if (/^```/.test(line)) fenced = !fenced;
    const pm = !fenced && PHOTO_LINE.exec(line);
    if (!pm) { chunk.push(line); continue; }
    flush();
    const ph = post.photos[pm[2]];
    const src = esc(origin + photoUrl(post.slug, pm[2]));
    const alt = esc(pm[1]);
    out.push(origin
      ? `<p><img src="${src}" alt="${alt}" width="${ph.w}" height="${ph.h}"></p>`
      : `<figure class="post-photo"><a href="${src}"><svg role="img" aria-label="${alt}" viewBox="0 0 ${ph.w} ${ph.h}" width="100%"><title>${alt}</title><image href="${src}" width="${ph.w}" height="${ph.h}"/></svg></a><figcaption class="note">${alt}</figcaption></figure>`);
  }
  flush();
  return out.join('');
}

const xmlClean = (s) => String(s).replace(/[\u0000-\u0008\u000B\u000C\u000E-\u001F￾￿]/g, '');

/** Builds /blog/page/N/, every post page and the Atom feeds; returns the generated pages and `indexHtml(lang)` for the /blog/ widget. */
export function buildBlog(env) {
  const { site, LANGS, T, layout, pagePath, pre, write, out, ORIGIN, langName, ctx, posts } = env;
  const pages = [];
  const B = (lang, k) => T(lang, `oxiscript.blog.${k}`);
  const perPage = Number(process.env.SITES_BLOG_PER_PAGE) || CONFIG.perPage; // env: test hook (pagination)
  const pageCount = Math.max(1, Math.ceil(posts.length / perPage));
  const idOf = (n) => (n === 1 ? 'blog' : `blog/page/${n}`);
  const postId = (p) => `blog/${p.slug}`;
  const dateHtml = (lang, d) => {
    const [y, m, day] = d.split('-').map(Number);
    return `<time datetime="${d}">${esc(B(lang, 'dateFormat').replace('{d}', day).replace('{m}', B(lang, 'months')[m - 1]).replace('{y}', y))}</time>`;
  };
  const bylineHtml = (lang, v) => `<p class="byline"><span class="by">${esc(B(lang, 'by'))} <span class="author" data-author="${esc(v.author)}">${esc(v.author)}</span></span> &middot; ${dateHtml(lang, v.date)}${v.ai ? ` &middot; <span class="ai-tag">${esc(B(lang, 'aiTag'))}</span>` : ''}</p>`;
  const feedHref = (lang) => `${pagePath(lang, 'blog')}feed.xml`;
  const noteFor = (lang, post) => {
    if (post.text[lang]) return '';
    const have = POST_LANGS.filter((l) => post.text[l]);
    if (have.length === 1 && lang !== 'la') return B(lang, have[0] === 'pl' ? 'onlyPl' : 'onlyEn');
    return B(lang, 'available').replace('{langs}', have.map(langName).join(', '));
  };

  const itemHtml = (lang, post) => {
    const vl = versionOf(post, lang);
    const v = post.text[vl];
    const note = noteFor(lang, post);
    const other = vl !== lang ? ` lang="${vl}"` : '';
    return `<article class="post-item"><h2 class="post-title"><a href="${pagePath(vl, postId(post))}"${other}${vl !== lang ? ` hreflang="${vl}"` : ''}>${esc(v.title)}</a></h2>${bylineHtml(lang, v)}<p${other}>${esc(v.summary)}</p>${note ? `<p class="note">${esc(note)}</p>` : ''}</article>`;
  };
  const pagerHtml = (lang, n) => {
    if (pageCount === 1) return '';
    const a = (k, label) => `<a class="btn" href="${pagePath(lang, idOf(k))}">${esc(label)}</a>`;
    return `<nav class="pager" aria-label="${esc(B(lang, 'pages'))}">${n > 1 ? a(n - 1, B(lang, 'newer')) : ''}<span class="note">${esc(B(lang, 'pageOf').replace('{n}', n).replace('{m}', pageCount))}</span>${n < pageCount ? a(n + 1, B(lang, 'older')) : ''}</nav>`;
  };
  const indexHtml = (lang, n = 1) => {
    const slice = posts.slice((n - 1) * perPage, n * perPage);
    const head = `<p class="note">${esc(B(lang, 'intro'))} <a href="${feedHref(lang)}">${esc(B(lang, 'feed'))}</a></p>`;
    return head + (slice.length ? slice.map((p) => itemHtml(lang, p)).join('') : `<p>${esc(B(lang, 'empty'))}</p>`) + pagerHtml(lang, n);
  };

  const emit = (lang, id, page, avail) => {
    const headExtra = `<link rel="alternate" type="application/atom+xml" title="${esc(B(lang, 'feedTitle'))}" href="${feedHref(lang)}">`;
    write(path.join(out, pagePath(lang, id), 'index.html'), layout(site, lang, id, page, { ...ctx, extraScript: '', noView: true, headExtra, langAvail: avail }));
    pages.push({ lang, id });
  };
  const html = (h) => ({ t: 'html', html: h });
  const fence = (l, code) => pre(code, l === 'oxs-err' ? 'oxs' : l);

  for (const lang of LANGS) {
    for (let n = 2; n <= pageCount; n++) {
      emit(lang, idOf(n), { title: `${B(lang, 'title')} (${n})`, h1: B(lang, 'title'), lead: '', desc: B(lang, 'desc'), blocks: [html(indexHtml(lang, n))] }, LANGS);
    }
  }
  for (const post of posts) {
    for (const [f, ph] of Object.entries(post.photos || {})) write(path.join(out, photoUrl(post.slug, f)), ph.data);
    const avail = LANGS.filter((l) => post.text[l]);
    for (const lang of avail) {
      const v = post.text[lang];
      const crumbs = `<p class="crumbs"><a href="${pagePath(lang, 'blog')}">${esc(B(lang, 'title'))}</a></p>`;
      // AI note: small and grey, at the end of the post (owner 2026-12-04)
      const ai = v.ai ? `<p class="ai-note" role="note">${esc(B(lang, 'aiTag'))}. ${esc(B(lang, 'aiNote'))}</p>` : '';
      const tags = v.tags.length ? `<p class="note tags">${v.tags.map((t) => `<span class="tag">${esc(t)}</span>`).join(' ')}</p>` : '';
      const back = `<p class="links lesson-nav"><a class="btn" href="${pagePath(lang, 'blog')}">${esc(B(lang, 'back'))}</a> <a class="btn" href="${feedHref(lang)}">${esc(B(lang, 'feed'))}</a></p>`;
      emit(lang, postId(post), {
        title: v.title, h1: v.title, lead: '', desc: v.summary,
        blocks: [html(crumbs), html(bylineHtml(lang, v) + tags), html(`<article class="post-body doc">${bodyHtml(post, v.body, (b) => mdToHtml(b, { shift: 0, fence }))}</article>`), html(ai + back)],
      }, avail);
    }
  }

  // Atom feeds: one per language, newest `feedEntries` posts, deterministic (no build time inside)
  const host = new URL(ORIGIN[site]).hostname;
  for (const lang of LANGS) {
    const origin = ORIGIN[site];
    const entries = posts.slice(0, CONFIG.feedEntries).map((post) => {
      const vl = versionOf(post, lang);
      const v = post.text[vl];
      const note = noteFor(lang, post);
      const content = `${v.ai ? `<p><em>${esc(T(vl, 'oxiscript.blog.aiTag'))}. ${esc(T(vl, 'oxiscript.blog.aiNote'))}</em></p>` : ''}${bodyHtml(post, v.body, (b) => mdToHtml(b, { shift: 1, fence: (l, code) => `<pre><code>${esc(code)}</code></pre>` }), origin)}`;
      return `<entry xml:lang="${vl}">
<id>tag:${host},${post.date}:${lang}/${post.slug}</id>
<title>${esc(xmlClean(v.title))}${note ? ` ${esc(note)}` : ''}</title>
<link rel="alternate" type="text/html" href="${esc(origin + pagePath(vl, postId(post)))}"/>
<published>${warsawIso(post.date, post.time)}</published>
<updated>${warsawIso(post.date, post.time)}</updated>
<author><name>${esc(xmlClean(v.author))}</name></author>${v.tags.map((t) => `\n<category term="${esc(t)}"/>`).join('')}
<summary>${esc(xmlClean(v.summary))}</summary>
<content type="html">${esc(xmlClean(content))}</content>
</entry>`;
    });
    const updated = posts.length ? warsawIso(posts[0].date, posts[0].time) : '2026-12-01T00:00:00Z';
    write(path.join(out, feedHref(lang)), `<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xml:lang="${lang}">
<id>tag:${host},2026-12-01:blog/${lang}</id>
<title>${esc(B(lang, 'feedTitle'))}</title>
<subtitle>${esc(B(lang, 'desc'))}</subtitle>
<link rel="self" type="application/atom+xml" href="${esc(origin + feedHref(lang))}"/>
<link rel="alternate" type="text/html" href="${esc(origin + pagePath(lang, 'blog'))}"/>
<updated>${updated}</updated>
<author><name>${esc(CONFIG.feedAuthor)}</name></author>
${entries.join('\n')}
</feed>
`);
  }
  return { pages, indexHtml };
}
