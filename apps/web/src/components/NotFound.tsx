import { Link } from '@tanstack/react-router'
import { Page } from './Layout'

/** What an address with no page shows: the root route's not-found view, and the 404 page the host serves. */
export function NotFound() {
  return (
    <Page>
      <div className="not-found">
        <h1>Nothing waiting here.</h1>
        <p>
          This page doesn’t exist. <Link to="/">Go back to the Mrow home page</Link>.
        </p>
      </div>
    </Page>
  )
}
