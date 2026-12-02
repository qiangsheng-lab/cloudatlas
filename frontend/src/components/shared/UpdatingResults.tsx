import { useCallback, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'

/** Leave the controls outside this region so another choice can supersede a pending request. */
export function UpdatingResults({ updating, children }: { updating: boolean; children: ReactNode }) {
  const { t } = useTranslation()
  const markSnapshot = useCallback((element: HTMLDivElement | null) => {
    if (element) element.inert = updating
  }, [updating])
  return <div className="updating-results">
    <div ref={markSnapshot} aria-busy={updating}>{children}</div>
    {updating && <span className="results-update-status" role="status">{t('common.updatingResults')}</span>}
  </div>
}
