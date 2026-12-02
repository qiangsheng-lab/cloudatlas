import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { isPreloadError, recoverFromPreloadError } from '../lib/preloadRecovery'

function shellResponse(entry: string): Response {
  return new Response(`<script type="module" src="${entry}"></script>`, {
    headers: { 'Content-Type': 'text/html' },
  })
}

function preloadError(payload = new TypeError('Could not fetch module')) {
  return Object.assign(new Event('vite:preloadError', { cancelable: true }), { payload })
}

describe('preload recovery', () => {
  let entry: HTMLScriptElement

  beforeEach(() => {
    sessionStorage.clear()
    entry = document.createElement('script')
    entry.type = 'module'
    entry.src = '/assets/index-old.js'
    document.head.append(entry)
  })

  afterEach(() => {
    entry.remove()
    sessionStorage.clear()
    vi.unstubAllGlobals()
  })

  it('checks for a new deployment and reloads only once for a stale entry', async () => {
    const reload = vi.fn()
    const fetcher = vi.fn().mockResolvedValue(shellResponse('/assets/index-new.js'))
    vi.stubGlobal('fetch', fetcher)

    await Promise.all([
      recoverFromPreloadError(preloadError(), reload),
      recoverFromPreloadError(preloadError(), reload),
    ])
    await recoverFromPreloadError(preloadError(), reload)

    expect(fetcher).toHaveBeenCalledExactlyOnceWith(window.location.href, { cache: 'no-store', mode: 'same-origin' })
    expect(reload).toHaveBeenCalledTimes(1)
  })

  it('allows a recovery for a different build without retrying an older one', async () => {
    const reload = vi.fn()
    const fetcher = vi.fn()
      .mockResolvedValueOnce(shellResponse('/assets/index-new.js'))
      .mockResolvedValueOnce(shellResponse('/assets/index-next.js'))
    vi.stubGlobal('fetch', fetcher)

    await recoverFromPreloadError(preloadError(), reload)
    entry.src = '/assets/index-new.js'
    await recoverFromPreloadError(preloadError(), reload)
    entry.src = '/assets/index-old.js'
    await recoverFromPreloadError(preloadError(), reload)

    expect(reload).toHaveBeenCalledTimes(2)
    expect(fetcher).toHaveBeenCalledTimes(2)
  })

  it('leaves failures on the current build available for a manual retry', async () => {
    const reload = vi.fn()
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(shellResponse('/assets/index-old.js')))
    const event = preloadError()

    await recoverFromPreloadError(event, reload)

    expect(reload).not.toHaveBeenCalled()
    expect(event.defaultPrevented).toBe(false)
    expect(isPreloadError(event.payload)).toBe(true)
    expect(isPreloadError(new Error('Component failed during render'))).toBe(false)
  })

  it('still allows a later recovery if the version check fails', async () => {
    const reload = vi.fn()
    vi.stubGlobal('fetch', vi.fn()
      .mockRejectedValueOnce(new TypeError('Offline'))
      .mockResolvedValueOnce(shellResponse('/assets/index-new.js')))

    await recoverFromPreloadError(preloadError(), reload)
    expect(reload).not.toHaveBeenCalled()
    await recoverFromPreloadError(preloadError(), reload)
    expect(reload).toHaveBeenCalledTimes(1)
  })
})
