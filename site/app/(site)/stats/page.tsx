import { DownloadStats } from '../../../components/DownloadStats'

// The owner's page. Cloudflare Access asks for a sign-in (site/README.md, "Downloads").
export const metadata = { title: 'Downloads · zerohead', robots: { index: false, follow: false } }

export default function Stats() {
  return <main id="main" className="inner article stats-page">
    <h1>Downloads</h1>
    <DownloadStats />
  </main>
}
