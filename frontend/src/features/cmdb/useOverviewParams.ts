import { useId, useLayoutEffect, useRef, useState } from 'react'
import { useLocation, useNavigationType, useSearchParams } from 'react-router-dom'

// Compose rapid filter and text edits before the router commits. Back, Forward and external links restore the URL.
export function useOverviewParams() {
  const [url, navigate] = useSearchParams()
  const location = useLocation()
  const action = useNavigationType()
  const owner = useId()
  const latest = useRef(url)
  const [params, setParams] = useState(url)
  useLayoutEffect(() => {
    if (action === 'REPLACE' && location.state?.topologyEditor === owner) return
    latest.current = url
    setParams(url)
  }, [url, action, location.key, location.state, owner])
  function change(values: Record<string, string | undefined>) {
    const next = new URLSearchParams(latest.current)
    for (const [key, value] of Object.entries(values)) { if (value) next.set(key, value); else next.delete(key) }
    latest.current = next
    setParams(next)
    navigate(next, { replace: true, preventScrollReset: true, state: { topologyEditor: owner } })
  }
  return { params, change }
}
