'use client'

import { useEffect, useState } from 'react'

export function DownloadCount() {
  const [total, setTotal] = useState(0)
  useEffect(() => {
    const abort = new AbortController()
    fetch('/api/downloads', { signal: abort.signal }).then(async response => {
      const count = response.ok ? (await response.json()).total : 0
      if (typeof count === 'number') setTotal(count)
    }).catch(() => {})
    return () => abort.abort()
  }, [])
  if (total <= 0) return null
  return <> · {new Intl.NumberFormat('en-US').format(total)} {total === 1 ? 'download' : 'downloads'}</>
}
