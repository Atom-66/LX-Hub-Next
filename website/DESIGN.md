# LX-Hub-Next website design system

The site is a static, self-contained `website/` directory (no build step, no package manifest).
It follows the shared **Atomic Visual System v3 — "Matte Technical"** language: flat matte
surfaces, 1 px hairlines, technical cyan identity, real product screenshots and dense,
engineering-first typography. All CSS is inline per page; fonts and images are self-hosted.

## Tokens

Defined in `:root` in `index.html`, `legal.html` and `404.html` (keep the three in sync).
Token names match the shared v3 contract:

| Token | Value | Use |
|---|---|---|
| `--color-bg` | `#101214` | Page background, terminal/code fill, inactive control fill |
| `--color-surface` | `#181B1E` | Cards, header, footer, inputs-like surfaces |
| `--color-surface-hover` | `#22262A` | Hover state for nav items, tabs, buttons |
| `--color-border` | `#30363C` | 1 px hairline borders, dividers, card outlines |
| `--color-border-strong` | `#5F6C79` | Borders of interactive controls (≥ 3:1 against `--color-bg`) |
| `--color-text` | `#E8EAED` | Primary text (15.6:1 on bg, 14.4:1 on surface) |
| `--color-text-muted` | `#9BA3AC` | Secondary text, captions, metadata (7.4:1 on bg) |
| `--color-accent` | `#46B5C4` | Brand accent: icons, focus ring, primary button fill |
| `--color-accent-strong` | `#72C9D6` | AA-safe accent **text** tint (9.9:1 on bg, 9.1:1 on surface) |
| `--color-on-accent` | `#0A1415` | Ink on accent fills (7.7:1 on `#46B5C4`) |
| `--font-sans` | `"Inter", ui-sans-serif, system-ui, …` | UI and prose |
| `--font-mono` | `"JetBrains Mono", ui-monospace, …` | Code, commands, IDs, eyebrows, labels, stats |
| `--radius-sm` | `4px` | Badges, inline code, copy button |
| `--radius-button` | `6px` | Buttons, tabs, nav links, toggle |
| `--radius-card` | `8px` | Cards, terminal, callouts |
| `--radius-lg` | `12px` | Reserved for composed panels (screenshots use 10px) |
| `--space-1` … `--space-9` | `4 / 8 / 12 / 16 / 24 / 32 / 48 / 64 / 96px` | Spacing scale |
| `--container-width` | `1280px` | `.wrap` max width (24px gutters, 18px ≤ 640px) |
| `--header-height` | `64px` | Sticky header and scroll-padding offset |
| `--transition-fast` / `--transition-normal` | `120ms` / `180ms` | Hover/focus transitions only |

Status colors in copy (G-Shift / capability badges) use the accent tint; unsupported or
descriptor-only items use a dashed muted badge rather than color alone.

## Typography

- H1: `clamp(2.375rem, 4.5vw, 3rem)` — 38–48px, tight tracking, max ~19ch.
- H2: `clamp(1.75rem, 3vw, 2rem)` — 28–32px.
- H3 / card titles: `1.25rem` (20px); subsection heading `1.375rem` (22px).
- Body: 16px / 1.6; lead 16px / 1.65; card and feature copy 15px / 1.55.
- Buttons and tabs: 14px, weight 600, 36–42px height.
- Metadata, badges, eyebrows, captions: 12–13px, mostly mono.
- Tracking is normal except small-caps mono labels (`.04–.07em`).

## Components & conventions

- **Header/nav:** 64px sticky bar, solid `--color-bg`, 1px bottom hairline — no blur or
  translucent fills. Desktop shows inline links; ≤ 860px collapses to a 40px menu button
  controlling `#primary-nav` with `aria-expanded`, `aria-controls`, Escape-to-close,
  link-click close and outside-click close. Skip link targets `#main`.
- **Buttons:** `.btn-primary` (accent fill, dark ink), `.btn-secondary` (surface + strong
  border). Hover/active/disabled/`aria-busy`/`:focus-visible` states are defined. No pills:
  radius is 6px.
- **Sections:** 64px vertical padding (48px ≤ 640px) with 1px hairline separators; headings
  capped at 720px measure. No gradient or glow backgrounds.
- **Hero:** asymmetric two-column layout at desktop — headline, lead, CTAs and copyable
  install command on the left; a bordered "Project snapshot" spec card (stack, transport,
  audio, descriptor count, telemetry, local control, interface language, license) on the
  right. Collapses to one column ≤ 900px. The hero stats live in that spec card rather than
  a separate row of counters.
- **Eyebrows:** mono uppercase label with a 6px square accent marker.
- **Cards:** 1px hairline, 8px radius, 20px padding, no shadows; hover does not lift
  non-interactive cards. Badges are 12px mono rectangles with 4px radius.
- **Screenshots:** real 1600×1000 PNG captures only (`app-main.png`, `app-profiles.png`,
  `app-buttons.png`, `app-lighting.png`) in 16:10 frames with a 1px border and 10px radius.
  Full-width lead capture, then a 3-up row on desktop (2-up ≤ 1024px, 1-up ≤ 640px).
  Figures stay hidden until the image loads; missing files are removed and the section hides
  when no captures remain. `app-lighting.png` is the real G903 HERO demo capture.
- **Tabs/terminal:** install uses a two-column layout at desktop (requirements + udev note
  on the left, full-width segmented tabs and terminal on the right; single column ≤ 900px).
  Tabs use `role="tablist"`/`tab`/`tabpanel` with roving `tabindex`, arrow/Home/End keys and
  `aria-selected`. Code blocks scroll horizontally inside the terminal rather than widening
  the page.
- **FAQ:** two-column layout at desktop (section heading on the left, accordion on the
  right; single column ≤ 900px). Native `<details>/<summary>` with a mono `+`/`−` marker,
  minus-free default disclosure styling and a 74ch cap on answer measure.
- **Footer:** brand, legal disclaimer, text links and a mono meta row separated by a hairline.

## Motion & accessibility

- Transitions are limited to color/background/border/top at 120–180ms; there is no
  scroll-jacking, marquee or decorative animation. `prefers-reduced-motion: reduce` disables
  smooth scrolling and transitions.
- Focus indicator is a 2px `--color-accent` outline with 2px offset (inset for summaries and
  tab panels). Interactive control borders use `--color-border-strong`.
- Landmarks: one `<header>`, one `<nav>` per nav region, `<main id="main">`, `<footer>`.
  One `<h1>` per page; headings do not skip levels.
- Targets are ≥ 32–42px high; nav links, tabs and buttons are fully keyboard operable.
- Text contrast targets WCAG 2.2 AA: body 14–15:1, muted 6.8–7.4:1, accent text 9–10:1.
- Headings use `text-wrap: balance` and prose uses `text-wrap: pretty` where supported.
- No horizontal overflow from 360px to 1920px: grids use `minmax(0, 1fr)`, long commands
  ellipsize in `.cmd-box`, code scrolls inside `.terminal`/FAQ, and inline code wraps.

## Assets, fonts & CSP

- `logo.svg` and `favicon.svg` are unfurnished brand assets and must not be edited.
- Fonts live in `website/fonts/`: Inter and JetBrains Mono variable woff2 files (latin and
  latin-ext subsets) with their SIL Open Font License texts (`LICENSE-inter.txt`,
  `LICENSE-jetbrains-mono.txt`). They are declared with `@font-face` and `font-display: swap`.
- `_headers` keeps the strict CSP (`default-src 'self'`, inline styles/scripts allowed,
  `font-src 'self'`, `img-src 'self' data:`). The site loads no third-party scripts, fonts,
  styles or images; external links are plain anchors with `rel="noopener"`.
- Fonts are cached for one year under `/fonts/*`; HTML is revalidated on every request.

## Files

- `index.html` — landing page (hero, screenshots, supported hardware, features, install, FAQ).
- `legal.html` — legal notices, clean-room statement, privacy, license.
- `404.html` — static not-found card linking back to `/`.
- `fonts/` — self-hosted Inter + JetBrains Mono woff2 and license texts.
- `app-*.png` — real desktop-app captures (1600×1000).
- `_headers` — security headers, CSP and cache policy.
