/**
 * The site's public origin. Canonical URLs, og:image, robots.txt's Sitemap line and the sitemap all
 * build on it, and vite.config.ts reads it to generate the last two. It lives on its own, away from
 * site.ts, because site.ts also reads the app's version, which only exists once the app is bundled.
 */
export const SITE = 'https://mrow.wania.app'
