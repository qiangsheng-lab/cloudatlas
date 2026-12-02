const entrySelector = 'script[type="module"][src]'
const preloadErrors = new WeakSet<Error>()
let checkingBuild = false

export function isPreloadError(error: Error | null): boolean {
  return error !== null && preloadErrors.has(error)
}

export async function recoverFromPreloadError(
  event: Event & { payload?: unknown },
  reload: () => void,
): Promise<void> {
  if (event.payload instanceof Error) preloadErrors.add(event.payload)
  if (checkingBuild) return

  const runningEntry = document.querySelector(entrySelector)?.getAttribute('src')
  if (!runningEntry) return

  const reloadKey = `cloudatlas-preload-reload:${runningEntry}`
  checkingBuild = true
  try {
    if (sessionStorage.getItem(reloadKey)) return

    // Reload only when the server has a different entry bundle. The original
    // error still reaches React, including when the network check fails.
    const response = await fetch(window.location.href, { cache: 'no-store', mode: 'same-origin' })
    if (!response.ok || !response.headers.get('content-type')?.includes('text/html')) return

    const html = new DOMParser().parseFromString(await response.text(), 'text/html')
    const latestEntry = html.querySelector(entrySelector)?.getAttribute('src')
    if (!latestEntry || latestEntry === runningEntry) return

    sessionStorage.setItem(reloadKey, '1')
    reload()
  } catch {
    // The error boundary can still offer a manual retry.
  } finally {
    checkingBuild = false
  }
}
