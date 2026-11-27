import { Button } from '@cloudflare/kumo/components/button'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Modal } from '../../components/shared/Modal'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { SelectField } from '../../components/shared/SelectField'
import { useWorkspaceAccounts, type CollectionAccount } from './collectionAccounts'

export function ConnectionMaintenance({
  ws,
  onClose,
  onEdit,
  onProfile,
  onArchive,
}: {
  ws: string
  onClose: () => void
  onEdit: (account: CollectionAccount) => void
  onProfile: (account: CollectionAccount) => void
  onArchive: (account: CollectionAccount) => void
}) {
  const { t } = useTranslation(),
    query = useWorkspaceAccounts(ws)
  const [selected, select] = useState('')
  const eligible = query.data?.filter((a) => a.can_manage) || []
  const account = eligible.find((a) => a.id === selected) || (eligible.length === 1 ? eligible[0] : undefined)
  return (
    <Modal title={t('collection.maintenance')} onClose={onClose}>
      <ReportQueryState query={query}>
        <div className="space-y-4">
          <SelectField
            label={t('billingImport.cloudAccount')}
            value={account?.id || ''}
            onValueChange={select}
            items={[
              { value: '', label: t('billingImport.selectAccount') },
              ...eligible.map((a) => ({ value: a.id, label: a.name })),
            ]}
          />
          {account && (
            <div className="flex flex-wrap gap-2">
              <Button onClick={() => onEdit(account)}>{t('common.edit')}</Button>
              <Button onClick={() => onProfile(account)}>{t('ws.discovery')}</Button>
              <Button variant="secondary-destructive" onClick={() => onArchive(account)}>
                {t('common.delete')}
              </Button>
            </div>
          )}
        </div>
      </ReportQueryState>
    </Modal>
  )
}
