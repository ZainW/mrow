import { createFileRoute } from '@tanstack/react-router'
import { NotFound } from '../components/NotFound'

/**
 * Prerendered to 404.html, which Cloudflare serves for any address with no page
 * (`not_found_handling` in wrangler.jsonc). Nothing links here and it stays out of the sitemap.
 * It sets no head of its own: at any other address the client draws the root's not-found view over
 * it, whose title is the root's.
 */
export const Route = createFileRoute('/404')({
  component: NotFound,
})
