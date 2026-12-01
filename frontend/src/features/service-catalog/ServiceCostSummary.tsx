import { useTranslation } from 'react-i18next'

export type ServiceCostFields = {
  currency: string
  from?: string
  through?: string
  basis?: 'service_cost'
  service_cost?: number | null
  billed_amount?: number | null
  breakdown?: {
    direct: number | null
    amortized_prepaid: number | null
    allocated_k8s: number | null
  }
  coverage?: {
    prepaid_unresolved: number
    unallocated_cluster_workloads: number
  }
}

export function ServiceCostSummary({
  data,
  billedFallback,
  legacyTitle,
}: {
  data: ServiceCostFields
  billedFallback: number | null
  legacyTitle: string
}) {
  const { t, i18n } = useTranslation()
  const isServiceCost = data.basis === 'service_cost'
  const amount = isServiceCost ? data.service_cost : billedFallback
  const money = new Intl.NumberFormat(i18n.language, { style: 'currency', currency: data.currency })
  const entries = [
    { label: 'governance.serviceCostDirect', amount: data.breakdown?.direct },
    { label: 'governance.serviceCostAmortized', amount: data.breakdown?.amortized_prepaid },
    { label: 'governance.serviceCostAllocatedK8s', amount: data.breakdown?.allocated_k8s },
  ]
  const { prepaid_unresolved = 0, unallocated_cluster_workloads = 0 } = data.coverage ?? {}

  return (
    <>
      <h3 className="panel-title">{isServiceCost ? t('governance.serviceCost') : legacyTitle}</h3>
      <p className="text-lg font-semibold tabular-nums">
        {amount == null ? t(isServiceCost ? 'governance.noServiceCost' : 'governance.noBills') : money.format(amount)}
      </p>
      {data.from && data.through && (
        <p className="text-sm text-secondary">
          <time dateTime={data.from}>{data.from}</time> – <time dateTime={data.through}>{data.through}</time> · {data.currency}
        </p>
      )}
      {isServiceCost && (
        <>
          <dl className="space-y-1 text-sm">
            {entries.map(entry => (
              <div key={entry.label} className="grid grid-cols-[minmax(0,1fr)_auto] gap-3">
                <dt className="text-secondary">{t(entry.label)}</dt>
                <dd className="tabular-nums">
                  {entry.amount == null ? t('governance.noServiceCostEntries') : money.format(entry.amount)}
                </dd>
              </div>
            ))}
            <div className="grid grid-cols-[minmax(0,1fr)_auto] gap-3 border-t border-edge pt-2">
              <dt>{t('governance.serviceCostBilled')}</dt>
              <dd className="tabular-nums">
                {data.billed_amount == null ? t('governance.noServiceCostEntries') : money.format(data.billed_amount)}
              </dd>
            </div>
          </dl>
          {(prepaid_unresolved > 0 || unallocated_cluster_workloads > 0) && (
            <ul className="list-disc space-y-1 ps-5 text-sm text-secondary">
              {prepaid_unresolved > 0 && (
                <li>{t('governance.serviceCostUnresolvedPrepaid', { count: prepaid_unresolved })}</li>
              )}
              {unallocated_cluster_workloads > 0 && (
                <li>{t('governance.serviceCostUnallocatedWorkloads', { count: unallocated_cluster_workloads })}</li>
              )}
            </ul>
          )}
        </>
      )}
    </>
  )
}
