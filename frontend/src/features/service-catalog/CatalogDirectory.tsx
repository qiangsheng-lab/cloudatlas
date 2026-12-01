import { Fragment, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router-dom'
import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { Table } from '@cloudflare/kumo/components/table'
import { CaretDownIcon, CaretRightIcon } from '@phosphor-icons/react'
import PaginationBar from '../../components/PaginationBar'
import { PageTabs } from '../../components/shared/PageTabs'
import { SelectField } from '../../components/shared/SelectField'
import type { BusinessEnumField } from './BusinessEnumFields'
import { dimensionForCatalog, perspectiveLink } from '../cmdb/perspective'
import { catalogLabel, catalogLabels, type CatalogData, type CatalogEntry, type CatalogLevel, type Deployment, type Editor } from './types'

const levels: CatalogLevel[] = ['teams', 'products', 'applications', 'services']
const parentLevel = { products: 'teams', applications: 'products', services: 'applications' } as const
const childLevel = { teams: 'products', products: 'applications', applications: 'services' } as const

const parentField = { teams: 'team_id', products: 'product_id', applications: 'application_id' } as const

function indexEntries(entries: CatalogEntry[]) {
  return new Map(entries.map(entry => [entry.id, entry]))
}

export function CatalogDirectory({ data, edit, openDeployment, initialService, enumFields = [] }: {
  data: CatalogData
  enumFields?: BusinessEnumField[]
  initialService: string | null
  edit: (editor: Editor) => void
  openDeployment: (deployment: Deployment, writable: boolean) => void
}) {
  const { t } = useTranslation()
  const [level, setLevel] = useState<CatalogLevel>('services')
  const [parentId, setParentId] = useState('')
  const [search, setSearch] = useState('')
  const [page, setPage] = useState(() => Math.floor(Math.max(0, data.services.findIndex(item => item.id === initialService)) / 20) + 1)
  const [perPage, setPerPage] = useState(20)
  const [expanded, setExpanded] = useState(initialService ?? '')
  const initialRow = useRef<HTMLButtonElement>(null)
  useEffect(() => { initialRow.current?.scrollIntoView?.({ block: 'nearest' }) }, [])
  const entries = { ...data, products: data.products ?? [], applications: data.applications ?? [] }
  const teams = indexEntries(entries.teams)
  const products = indexEntries(entries.products)
  const applications = indexEntries(entries.applications)
  const parent = level === 'teams' ? undefined : parentLevel[level]
  const child = level === 'services' ? undefined : childLevel[level]
  const childCounts = new Map<string, number>()
  const parentIds = level === 'services' ? data.deployments.map(item => item.catalog_service_id)
    : entries[childLevel[level]].map(item => item[parentField[level]])
  for (const id of parentIds) {
    if (id) childCounts.set(id, (childCounts.get(id) ?? 0) + 1)
  }
  const term = search.trim().toLocaleLowerCase()
  const rows = entries[level].map(item => {
    const app = applications.get(item.application_id ?? '')
    const product = products.get(app?.product_id ?? item.product_id ?? '')
    const team = teams.get(product?.team_id ?? item.team_id ?? '')
    return { item, team, product, app }
  }).filter(({ item, team, product, app }) => {
    const immediateParent = level === 'services' ? app : level === 'applications' ? product : team
    if (parentId && immediateParent?.id !== parentId) return false
    return !term || [item, team, product, app].some(entry => entry && catalogLabel(entry).toLocaleLowerCase().includes(term))
      || item.system_name?.toLocaleLowerCase().includes(term)
  })
  const totalPages = Math.max(1, Math.ceil(rows.length / perPage))
  const currentPage = Math.min(page, totalPages)
  const showTeam = level !== 'teams'
  const showProduct = level === 'applications' || level === 'services'
  const showApplication = level === 'services'
  const columns = 3 + Number(showTeam) + Number(showProduct) + Number(showApplication)

  function navigate(next: CatalogLevel, newParent = '') {
    setLevel(next)
    setParentId(newParent)
    setSearch('')
    setExpanded('')
    setPage(1)
  }

  return <section className="panel">
    <PageTabs className="px-4 pt-2" value={level} onValueChange={next => navigate(next)}
      tabs={levels.map(value => ({ value, label: `${t(`catalog.${value}`)} (${entries[value].length})` }))} />
    <div className="flex flex-wrap items-end gap-3 p-4">
      <search className="flex min-w-0 grow flex-wrap items-end gap-3">
        <Input type="search" label={t('common.search')} name="catalog-search" className="w-full sm:w-60"
          placeholder={t('catalog.searchPlaceholder')} value={search} onChange={e => { setSearch(e.target.value); setPage(1) }} />
        {parent && <SelectField label={t(`catalog.${parent}`)} name="catalog-filter" className="w-full sm:w-64"
          value={parentId} onValueChange={value => { setParentId(value); setPage(1) }}
          items={[{ value: '', label: t('catalog.all') }, ...entries[parent].map(item => ({ value: item.id, label: catalogLabel(item) }))]} />}
      </search>
      {data.can_edit_catalog && <Button variant="primary" onClick={() => edit({ kind: 'entry', level, parentId })}>
        {t(catalogLabels[level].new)}
      </Button>}
    </div>
    <div className="table-scroll" tabIndex={0} role="region" aria-label={t(`catalog.${level}`)}>
      <Table aria-label={t(`catalog.${level}`)}>
        <Table.Header variant="compact"><Table.Row>
          <Table.Head>{t('catalog.name')}</Table.Head>
          {showTeam && <Table.Head>{t('catalog.department')}</Table.Head>}
          {showProduct && <Table.Head>{t('catalog.product')}</Table.Head>}
          {showApplication && <Table.Head>{t('catalog.applicationSystem')}</Table.Head>}
          <Table.Head>{child ? t(`catalog.${child}`) : t('ws.deployments')}</Table.Head>
          <Table.Head>{t('common.actions')}</Table.Head>
        </Table.Row></Table.Header>
        <Table.Body>{rows.slice((currentPage - 1) * perPage, currentPage * perPage).map(({ item, team, product, app }) => {
          const showDetails = level === 'services' && expanded === item.id
          return <Fragment key={item.id}><Table.Row>
            <Table.Cell>
              <button type="button" className="inline-flex items-center gap-1.5 text-left font-medium text-accent"
                ref={level === 'services' && item.id === initialService ? initialRow : undefined}
                aria-expanded={level === 'services' ? showDetails : undefined}
                onClick={() => child ? navigate(child, item.id) : setExpanded(showDetails ? '' : item.id)}>
                {showDetails ? <CaretDownIcon aria-hidden="true" /> : <CaretRightIcon aria-hidden="true" />}{item.name}
              </button>
              {item.code && item.code !== item.name && <div className="ps-5 text-xs text-muted">{item.code}</div>}
            </Table.Cell>
            {showTeam && <Table.Cell>{team?.name ?? '—'}</Table.Cell>}
            {showProduct && <Table.Cell>{product?.name ?? '—'}</Table.Cell>}
            {showApplication && <Table.Cell>{app?.name ?? item.system_name ?? '—'}</Table.Cell>}
            <Table.Cell>{childCounts.get(item.id) ?? 0}</Table.Cell>
            <Table.Cell><div className="flex items-center gap-2">
              <Link className="text-link whitespace-nowrap" to={perspectiveLink(dimensionForCatalog[level], item.id)}>{t('perspective.open')}</Link>
              {data.can_edit_catalog && <>
              <Button size="sm" variant="ghost" onClick={() => edit({ kind: 'entry', level, value: item })}>{t('common.edit')}</Button>
              <Button size="sm" variant="secondary-destructive" onClick={() => edit({ kind: 'delete', resource: level, value: item })}>{t('common.delete')}</Button>
              </>}
            </div></Table.Cell>
          </Table.Row>
          {showDetails && <Table.Row><Table.Cell colSpan={columns} className="bg-subtle">
            <div className="flex flex-wrap items-center gap-4">
              <Link className="text-accent" to={'/object-storage?service=' + item.id}>{t('storage.serviceBuckets')}</Link>
              {data.can_edit_deployments && <Button size="sm" onClick={() => edit({ kind: 'bind', service: item })}>{t('services.addCi')}</Button>}
            </div>
            {item.enum_values && <dl className="my-2 flex flex-wrap gap-x-5 gap-y-1">{enumFields.map(field=>{
              const choice=field.choices.find(c=>c.code===item.enum_values?.[field.key])
              return choice && <div key={field.key} className="flex gap-2"><dt className="text-muted">{field.label}</dt><dd>{choice.label}</dd></div>
            })}</dl>}
            {childCounts.has(item.id) ? <ul className="mt-2 space-y-1">{data.deployments.filter(d => d.catalog_service_id === item.id).map(d => {
              const label = d.is_default ? t('catalog.defaultDeployment') : d.display_name || d.name
              return <li key={d.id}><button className="inline-flex items-center gap-3 py-1 text-accent"
                onClick={() => openDeployment({ ...d, display_name: label }, data.can_edit_deployments)}>
                {label}<span className="text-secondary">{t('catalog.ciCount', { count: d.ci_count })}</span>
              </button></li>
            })}</ul> : <p className="mt-2 text-muted">{t('catalog.noDeployment')}</p>}
          </Table.Cell></Table.Row>}
          </Fragment>
        })}</Table.Body>
      </Table>
    </div>
    <PaginationBar total={rows.length} page={currentPage} totalPages={totalPages} perPage={perPage}
      onPageChange={setPage} onPerPageChange={value => { setPerPage(value); setPage(1) }} />
  </section>
}
