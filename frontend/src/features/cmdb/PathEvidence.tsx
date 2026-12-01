import { NetworkEvidence } from './NetworkEvidence'
import { RelationEvidenceList } from './RelationEvidenceList'
import { useOrgStore } from '../../store/orgStore'
import { ImpactLink } from './ImpactLink'
import { Layers, Route } from 'lucide-react'
import { useId } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router-dom'
import { recordedLabel } from './overviewGraph'
import type { PathStep } from './perspective'
import './perspective.css'

const ciLink = (id: string) => `/ci-topology?view=graph&ci=${encodeURIComponent(id)}`

export function PathEvidence({ path, resourceId }: { path: PathStep[]; resourceId: string | null }) {
  const { t } = useTranslation()
  const orgId = useOrgStore((s) => s.currentOrg?.id)
  const heading = useId()
  if (!path.length) return null
  return (
    <div className="perspective-proof">
      <h4 id={heading}>
        <Route size={15} />
        {t('perspective.shortest')}
      </h4>
      <ol aria-labelledby={heading}>
        <li>
          <span className="proof-node">
            <Layers size={14} />
            {path[0].source_name}
          </span>
          <small>{t('perspective.by.deployment')}</small>
        </li>
        {path.map((step) => {
          const id = step.reversed ? step.source_id : step.target_id
          const name = step.reversed ? step.source_name : step.target_name
          const arrow = !step.directed ? '↔' : step.reversed ? '←' : '→'
          return (
            <li key={step.id + step.channel}>
              <span className="proof-edge">
                <span aria-hidden="true">{arrow} </span>
                {recordedLabel(step, t)}
                <span className="sr-only">
                  {' '}
                  ·{' '}
                  {t(
                    !step.directed
                      ? 'modelTopology.symmetric'
                      : step.reversed
                        ? 'perspective.upstream'
                        : 'perspective.downstream',
                  )}
                </span>
              </span>
              <Link className="proof-node" to={ciLink(id)}>
                {name}
              </Link>
              {orgId && <ImpactLink orgId={orgId} id={id} name={name} compact />}
              {orgId && step.kind === 'registered_backend' && <NetworkEvidence orgId={orgId} deploymentId={path.find(s=>s.channel==='service')?.source_id} edgeId={step.id} />}
              {step.evidence && step.evidence.length > 0 && (
                <details className="basis-full">
                  <summary className="cursor-pointer text-xs text-accent">{t('cmdbExt.sources')}</summary>
                  <RelationEvidenceList evidence={step.evidence} />
                </details>
              )}
            </li>
          )
        })}
      </ol>
      {resourceId && (
        <p className="proof-resource">
          <span>{t('storage.resourceId')}</span> <code>{resourceId}</code>
        </p>
      )}
    </div>
  )
}
