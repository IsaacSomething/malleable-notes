// Everything for search engines and AI assistants that has to be made at build time:
//   index.html   the page's markup, the head tags and the structured data
//   robots.txt, sitemap.xml, llms.txt, llms-full.txt, 404.html and the IndexNow key
// The words come from src/content.ts. The site's address and the verification codes come from
// the environment (.env.example lists them).
import type { Plugin } from 'vite';
import * as text from '../src/content.ts';
import { DESCRIPTION, DOWNLOAD_URL, NAME, RELEASE_NOTES_URL, REPO_URL, TITLE } from '../src/content.ts';
import { SHELL } from '../src/shell.ts';

export type Settings = Partial<Record<string, string>>;

const OG_ALT = `${NAME}: ${text.TAGLINE}`;

/** Search and answer crawlers, then training crawlers. Everyone is allowed; see robots(). */
const AI_SEARCH = [
  'OAI-SearchBot',
  'ChatGPT-User',
  'Claude-SearchBot',
  'Claude-User',
  'PerplexityBot',
  'Perplexity-User',
  'DuckAssistBot',
  'MistralAI-User',
];
const AI_TRAINING = [
  'GPTBot',
  'ClaudeBot',
  'Google-Extended',
  'Applebot-Extended',
  'meta-externalagent',
  'CCBot',
  'Amazonbot',
];

/** The address the site is published at, ending in a slash, or '' while it is not known. */
function siteUrl(value = '') {
  if (!value.trim()) return '';
  const url = new URL(value.trim()); // throws on a typo, which should stop the build
  if (url.protocol !== 'https:') throw new Error(`SITE_URL must start with https://, not "${value}"`);
  if (url.search || url.hash) throw new Error(`SITE_URL must not have a ? or # in it: "${value}"`);
  return url.href.endsWith('/') ? url.href : `${url.href}/`;
}

const escape = (value: string) =>
  value.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;').replace(/>/g, '&gt;');

const meta = (key: 'name' | 'property', name: string, content: string) =>
  `<meta ${key}="${name}" content="${escape(content)}">`;

function head(url: string, settings: Settings) {
  const tags = [
    `<title>${escape(TITLE)}</title>`,
    meta('name', 'description', DESCRIPTION),
    meta('name', 'robots', 'index, follow, max-snippet:-1, max-image-preview:large'),
    meta('name', 'application-name', NAME),
    meta('property', 'og:type', 'website'),
    meta('property', 'og:site_name', NAME),
    meta('property', 'og:locale', 'en_US'),
    meta('property', 'og:title', TITLE),
    meta('property', 'og:description', DESCRIPTION),
    meta('name', 'twitter:card', url ? 'summary_large_image' : 'summary'),
    meta('name', 'twitter:title', TITLE),
    meta('name', 'twitter:description', DESCRIPTION),
    `<link rel="alternate" type="text/markdown" title="${escape(NAME)} as Markdown" href="./llms-full.txt">`,
  ];
  // These only work as full addresses, so they wait for SITE_URL.
  if (url) {
    const image = `${url}og-image.png`;
    tags.push(
      `<link rel="canonical" href="${escape(url)}">`,
      meta('property', 'og:url', url),
      meta('property', 'og:image', image),
      meta('property', 'og:image:type', 'image/png'),
      meta('property', 'og:image:width', '1200'),
      meta('property', 'og:image:height', '630'),
      meta('property', 'og:image:alt', OG_ALT),
      meta('name', 'twitter:image', image),
      meta('name', 'twitter:image:alt', OG_ALT),
    );
  }
  const codes = [
    ['google-site-verification', settings.SITE_GOOGLE_VERIFICATION],
    ['msvalidate.01', settings.SITE_BING_VERIFICATION],
    ['yandex-verification', settings.SITE_YANDEX_VERIFICATION],
  ];
  for (const [name, code] of codes) if (code) tags.push(meta('name', name!, code.trim()));

  // "<" is escaped so that no text can end the script element early.
  const data = JSON.stringify(structuredData(url)).replace(/</g, '\\u003c');
  tags.push(`<script type="application/ld+json">${data}</script>`);
  return tags.join('\n  ');
}

/** schema.org description of the site, the app and the questions. No price or rating: there are none. */
function structuredData(url: string) {
  const id = (part: string) => `${url}#${part}`;
  const at = (address: string) => (url ? { url: address } : {});
  return {
    '@context': 'https://schema.org',
    '@graph': [
      { '@type': 'WebSite', '@id': id('website'), name: NAME, description: DESCRIPTION, inLanguage: 'en', ...at(url) },
      {
        '@type': 'WebPage',
        '@id': id('webpage'),
        name: TITLE,
        description: DESCRIPTION,
        inLanguage: 'en',
        isPartOf: { '@id': id('website') },
        about: { '@id': id('app') },
        ...at(url),
      },
      {
        '@type': 'SoftwareApplication',
        '@id': id('app'),
        name: NAME,
        description: DESCRIPTION,
        applicationCategory: 'UtilitiesApplication',
        applicationSubCategory: 'Note-taking app',
        operatingSystem: 'Windows, macOS 14 or newer, Linux',
        featureList: [
          'Interface rewritten at runtime by your own AI',
          'Every change to the interface can be undone',
          'Works with local models, coding agents and API keys',
          'Notes stored on your computer, with daily backups, Trash and history',
          'Light, Dark and Reading themes',
          'Export to Markdown and JSON',
        ],
        releaseNotes: RELEASE_NOTES_URL,
        downloadUrl: DOWNLOAD_URL,
        sameAs: REPO_URL,
        ...(url ? { url, image: `${url}og-image.png` } : {}),
      },
      {
        '@type': 'SoftwareSourceCode',
        '@id': id('source'),
        name: NAME,
        codeRepository: REPO_URL,
        programmingLanguage: ['Rust', 'JavaScript'],
        targetProduct: { '@id': id('app') },
      },
      {
        '@type': 'FAQPage',
        '@id': id('questions'),
        mainEntity: text.QUESTIONS.map(([question, answer]) => ({
          '@type': 'Question',
          name: question,
          acceptedAnswer: { '@type': 'Answer', text: bare(answer) },
        })),
      },
    ],
  };
}

function robots(url: string) {
  const group = (agents: string[]) => `${agents.map((a) => `User-agent: ${a}`).join('\n')}\nAllow: /\n`;
  return [
    '# Everyone may read this site, search engines and AI assistants included.\nUser-agent: *\nAllow: /\n',
    '# AI crawlers are named so that either group can be turned away: change its Allow to Disallow\n' +
      '# (in seo/plugin.ts).\n\n# Search and answering questions\n' +
      group(AI_SEARCH),
    `# Training models\n${group(AI_TRAINING)}`,
    ...(url ? [`Sitemap: ${url}sitemap.xml\n`] : []),
  ].join('\n');
}

const sitemap = (url: string, day: string) => `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
  <url>
    <loc>${escape(url)}</loc>
    <lastmod>${day}</lastmod>
  </url>
</urlset>
`;

/** The little markup content.ts allows, as Markdown. */
const plain = (value: string) =>
  value
    .replace(/<kbd>[^<]*<\/kbd>(?: <kbd>[^<]*<\/kbd>)*/g, (keys) =>
      [...keys.matchAll(/<kbd>([^<]*)<\/kbd>/g)].map((m) => m[1]).join('+'),
    )
    .replace(/<a href="([^"]*)"[^>]*>([^<]*)<\/a>/g, '[$2]($1)')
    .replace(/<strong>([^<]*)<\/strong>/g, '**$1**');

/** The little markup content.ts allows, as plain words: for data that has no place for a link. */
const bare = (value: string) => value.replace(/<[^>]*>/g, '');

/** https://llmstxt.org: a short summary with links, for an assistant deciding what to read. */
function llms(url: string) {
  const full = `${url || './'}llms-full.txt`;
  return `# ${NAME}

> ${DESCRIPTION}

${text.LEAD}

- Works with: ${text.AI_OPTIONS.map((o) => `${o.title} (${o.badge})`).join('; ')}.
- Notes are stored on your own computer. There is no account.
- Windows installer: download it from the link below, or build from source with Rust. It is not signed yet, so Windows may warn.
- Developed on Windows. macOS (14 or newer) and Linux are less tested.

## Read more

- [The whole site as Markdown](${full}): features, AI connections, privacy, building it, common questions
- [Download for Windows](${DOWNLOAD_URL}): the installer of the newest version
- [Source code](${REPO_URL}): the app, its README and build instructions
`;
}

function llmsFull(url: string) {
  const list = (items: string[]) => items.map((item) => `- ${item}`).join('\n');
  return `# ${NAME}

> ${DESCRIPTION}
${url ? `\nWebsite: ${url}\n` : ''}Source code: ${REPO_URL}

## Reshape by asking

${text.TAGLINE} ${text.LEAD}

## Every change is a version

${plain(text.VERSIONS)}

## Bring your own AI

${text.AI_INTRO}

${list(text.AI_OPTIONS.map((o) => `**${o.title}** (${o.badge}): ${o.detail}`))}

${text.AI_NOTE}

## Three themes

${list(text.THEME_CHOICES.map(([, name, description]) => `**${name}**: ${description}`))}

${text.THEMES_INTRO}

## Your notes stay yours

${text.NOTES_INTRO}

${list(text.FACTS.map(([name, detail]) => `**${name}**: ${detail}`))}

## Download or build it

${text.DOWNLOAD_INTRO}

[Download for Windows](${DOWNLOAD_URL})

${plain(text.DOWNLOAD_NOTE)}

### Build it from source

${plain(text.BUILD_INTRO)}

\`\`\`sh
${text.BUILD_COMMANDS}
\`\`\`

${text.BUILD_NOTE}

Keys:

${list(text.KEYS.map(([keys, does]) => `${keys.join('+')}: ${does}`))}

## Common questions

${text.QUESTIONS.map(([question, answer]) => `### ${question}\n\n${plain(answer)}`).join('\n\n')}
`;
}

/** Hosts such as GitHub Pages, Netlify and Cloudflare Pages show this for an unknown address. */
const notFound = (url: string) => `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="robots" content="noindex">
  <title>Page not found: ${escape(NAME)}</title>
  <style>
    :root { color-scheme: light dark; }
    body { margin: 0; min-height: 100vh; display: grid; place-content: center; text-align: center; padding: 24px;
      font: 15px/1.6 system-ui, "Segoe UI", sans-serif; background: light-dark(#fff, #2b2b2b); color: light-dark(#1b1b1d, #e8e8e8); }
    h1 { margin: 0 0 8px; font-size: 24px; }
    a { color: inherit; }
  </style>
</head>
<body>
  <main>
    <h1>There is no page here.</h1>
    <p><a href="${escape(url || '/')}">Go to ${escape(NAME)}</a></p>
  </main>
</body>
</html>
`;

export function seo(settings: Settings): Plugin {
  const url = siteUrl(settings.SITE_URL);
  const indexNow = settings.SITE_INDEXNOW_KEY?.trim() ?? '';
  if (indexNow && !/^[A-Za-z0-9-]{8,128}$/.test(indexNow)) {
    throw new Error('SITE_INDEXNOW_KEY must be 8 to 128 letters, digits or dashes');
  }

  return {
    name: 'note-ai-seo',
    transformIndexHtml: {
      order: 'post',
      handler(html) {
        const put = (page: string, marker: string, value: string) => {
          if (!page.includes(marker)) throw new Error(`index.html has lost its ${marker} marker`);
          return page.replace(marker, () => value);
        };
        return put(put(html, '<!--head-->', head(url, settings)), '<!--shell-->', SHELL);
      },
    },
    generateBundle() {
      const emit = (fileName: string, source: string) => this.emitFile({ type: 'asset', fileName, source });
      emit('robots.txt', robots(url));
      emit('llms.txt', llms(url));
      emit('llms-full.txt', llmsFull(url));
      emit('404.html', notFound(url));
      if (url) emit('sitemap.xml', sitemap(url, new Date().toISOString().slice(0, 10)));
      else this.warn('SITE_URL is not set: no sitemap, canonical address or sharing image. See .env.example.');
      if (indexNow) emit(`${indexNow}.txt`, indexNow);
    },
  };
}
