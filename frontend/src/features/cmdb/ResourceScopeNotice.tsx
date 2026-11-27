import { Button } from '@cloudflare/kumo/components/button'
import { useTranslation } from 'react-i18next'
import { useOrgStore, workspaceKey } from '../../store/orgStore'

/** An org ID in a link expresses intent, never permission to switch to it. */
export function ResourceScopeNotice({ requested }: { requested: string }) {
  const { t } = useTranslation()
  const target = useOrgStore((s) => s.organizations.find((org) => org.id === requested))
  const select = useOrgStore((s) => s.selectWorkspace)
  return (
    <div className="space-y-2" role="alert">
      <p>{t('business.scopeMismatch')}</p>
      {target && <Button onClick={() => select(workspaceKey(target))}>{t('cmdbExt.openWorkspace', { name: target.workspace?.name || target.name })}</Button>}
    </div>
  )
}
