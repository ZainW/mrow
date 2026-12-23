import { Link } from '@tanstack/react-router'
import { Page } from './Layout'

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
