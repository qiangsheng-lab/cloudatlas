import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import api from '../../lib/api'
import { Modal } from '../../components/shared/Modal'
import { SelectField } from '../../components/shared/SelectField'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { attributeError } from '../cmdb/AttributeFields'
interface Profile {
  supports_regions: boolean
  regions: string[]
  default_regions: string[]
  pool_id: string | null
  pools: { id: string; name: string }[]
}
export function DiscoveryProfile({
  ws,
  id,
  name,
  onClose,
}: {
  ws: string
  id: string
  name: string
  onClose: () => void
}) {
  const { t } = useTranslation(),
    endpoint = '/workspaces/' + ws + '/cloud-accounts/' + id + '/discovery-profile'
  const query = useQuery({
    queryKey: ['ws-profile', ws, id],
    queryFn: async ({ signal }) => (await api.get<{ data: Profile }>(endpoint, { signal })).data.data,
  })
  return (
    <Modal title={t('ws.discovery') + ' · ' + name} onClose={onClose}>
      <ReportQueryState query={query}>
        {query.data && <ProfileForm value={query.data} endpoint={endpoint} onClose={onClose} />}
      </ReportQueryState>
    </Modal>
  )
}
function ProfileForm({ value, endpoint, onClose }: { value: Profile; endpoint: string; onClose: () => void }) {
  const { t } = useTranslation(),
    client = useQueryClient(),
    [regions, setRegions] = useState(value.regions.join(', ')),
    [pool, setPool] = useState(value.pool_id || ''),
    [name, setName] = useState('')
  const save = useMutation({
    mutationFn: () =>
      api.put(endpoint, {
        regions: regions
          .split(',')
          .map((v) => v.trim())
          .filter(Boolean),
        pool_id: pool && pool !== 'new' ? pool : null,
        new_directory: pool === 'new' ? name.trim() : null,
      }),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: ['ws-profile'] })
      onClose()
    },
  })
  return (
    <form
      className="space-y-3"
      onSubmit={(e) => {
        e.preventDefault()
        save.mutate()
      }}
    >
      {value.supports_regions && (
        <Input
          label={t('ws.regions')}
          value={regions}
          placeholder={value.default_regions.join(', ') || t('ws.accountDefault')}
          onChange={(e) => setRegions(e.target.value)}
        />
      )}
      <SelectField
        label={t('ws.pool')}
        value={pool}
        onValueChange={setPool}
        items={[
          { value: '', label: t('ws.publicPool') },
          ...value.pools.map((d) => ({ value: d.id, label: d.name })),
          { value: 'new', label: t('ws.newPool') },
        ]}
      />
      {pool === 'new' && (
        <Input
          label={t('common.name')}
          value={name}
          required
          maxLength={160}
          onChange={(e) => setName(e.target.value)}
        />
      )}
      {save.isError && (
        <p role="alert" className="text-danger">
          {attributeError(save.error, t('ws.failed'))}
        </p>
      )}
      <Button type="submit" variant="primary" disabled={save.isPending || (pool === 'new' && !name.trim())}>
        {t('common.save')}
      </Button>
    </form>
  )
}
