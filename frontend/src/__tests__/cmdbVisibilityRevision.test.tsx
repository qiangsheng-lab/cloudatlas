import { act, renderHook, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import api from '../lib/api'
import { queryClient } from '../lib/queryClient'
import { useVisibilityRevision } from '../features/cmdb/useVisibilityRevision'

vi.mock('../lib/api', () => ({ default: { get: vi.fn() } }))

afterEach(() => {
  queryClient.clear()
  vi.restoreAllMocks()
  vi.clearAllMocks()
})

it('preserves an editor on catalog changes and clears protected results when their access narrows', async () => {
  function reply(data: string, access: string, restricted = false) {
    vi.mocked(api.get).mockResolvedValue({ data: { data, meta: { access_revision: access, restricted, can_manage: !restricted } } })
  }

  // An open form is keyed by the generation returned from this hook.
  const invalidate = vi.spyOn(queryClient, 'invalidateQueries')
  const reset = vi.spyOn(queryClient, 'resetQueries')
  reply('original', 'editor')
  const hook = renderHook(() => useVisibilityRevision('qa'))
  await waitFor(() => expect(queryClient.getQueryData(['cmdb-visibility', 'qa'])).toMatchObject({ data: 'original' }))
  reply('new-catalog', 'editor')
  act(() => { window.dispatchEvent(new Event('focus')) })
  await waitFor(() => expect(invalidate).toHaveBeenCalled())
  expect(reset).not.toHaveBeenCalled()
  expect(hook.result.current).toBe(0)

  reply('new-grant', 'limited', true)
  act(() => { window.dispatchEvent(new Event('focus')) })
  await waitFor(() => expect(hook.result.current).toBe(1))
  reply('moved-out-of-scope', 'limited', true)
  act(() => { window.dispatchEvent(new Event('focus')) })
  await waitFor(() => expect(hook.result.current).toBe(2))
  expect(reset).toHaveBeenCalledTimes(2)
  hook.unmount()
})
