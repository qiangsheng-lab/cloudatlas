import { Input } from '@cloudflare/kumo/components/input'
import { Button } from '@cloudflare/kumo/components/button'
import { SelectField } from '../components/shared/SelectField'
import { useState } from 'react'
import { useLocation, useSearchParams } from 'react-router-dom'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { isAxiosError } from 'axios'
import api from '../lib/api'
import { Modal } from '../components/shared/Modal'
import { CiPicker } from '../components/shared/CiPicker'
import { ReportQueryState } from '../components/shared/ReportQueryState'
import { topologyError } from '../features/cmdb/topologyError'
import { PageTabs } from '../components/shared/PageTabs'
import { CatalogHierarchy } from '../features/service-catalog/CatalogHierarchy'
import { BusinessTopology } from '../features/service-catalog/BusinessTopology'
import { BusinessEnumSettings, useBusinessEnums } from '../features/service-catalog/BusinessEnumFields'
import { CatalogDirectory } from '../features/service-catalog/CatalogDirectory'
import { catalogLabel, catalogLabels, type CatalogData, type Deployment, type Editor } from '../features/service-catalog/types'
import type { Organization } from '../types'

export type { Deployment } from '../features/service-catalog/types'

export function WorkspaceCatalog({ org, openDeployment }: {
  org: Organization
  openDeployment: (deployment: Deployment, writable: boolean) => void
}) {
  const { t } = useTranslation()
  const client = useQueryClient()
  const location = useLocation()
  const [params, setParams] = useSearchParams()
  const catalogView = params.has('service') || params.get('view') === 'catalog'
  const url = `/orgs/${org.id}/catalog`
  const query = useQuery({
    queryKey: ['workspace-catalog', org.id],
    queryFn: async ({ signal }) => (await api.get<{ data: CatalogData }>(url, { signal })).data.data,
  })
  const [editor, setEditor] = useState<Editor | null>(null)
  const [name, setName] = useState('')
  const [code, setCode] = useState('')
  const [team, setTeam] = useState('')
  const [product, setProduct] = useState('')
  const [application, setApplication] = useState('')
  const [enumChanges,setEnumChanges] = useState<Record<string,string|null>>({})
  const enums = useBusinessEnums(org.id,catalogView)
  const [serviceClass,setServiceClass] = useState('standard')
  const [system, setSystem] = useState('')
  const [deployment, setDeployment] = useState('')
  const [ci, setCi] = useState('')
  const [service, setService] = useState('')
  const data = query.data
  const mutation = useMutation({
    mutationFn: async (form: Editor) => {
      switch (form.kind) {
        case 'entry': {
          const bodies = {
            teams: { name: name.trim() },
            products: { name: name.trim(), code: code.trim(), team_id: team },
            applications: { name: name.trim(), code: code.trim(), product_id: product },
            services: {
              name: name.trim(), code: code.trim() || null, application_id: application || null, service_class: serviceClass,
              ...(Object.keys(enumChanges).length > 0 && { enum_values: enumChanges }),
              ...(!application && { team_id: team || null, system_name: system.trim() || null }),
            },
          }
          const endpoint = `${url}/${form.level}`
          return form.value ? api.put(`${endpoint}/${form.value.id}`, bodies[form.level]) : api.post(endpoint, bodies[form.level])
        }
        case 'bind':
          return api.post(`${url}/services/${form.service.id}/cis`, { ci_id: ci, deployment_id: deployment || null })
        case 'map':
          return api.put(`${url}/services/${service}/deployments/${form.deployment.id}`)
        case 'delete':
          return api.delete(`${url}/${form.resource}/${form.value.id}`)
      }
    },
    onSuccess: () => {
      // Catalog definitions and their ownership labels are shared across environments.
      for (const key of ['workspace-catalog', 'workspace-search', 'storage-service-choices', 'storage-overview', 'storage-detail', 'business-sets', 'business-set-members', 'business-set-preview', 'cmdb-dependencies', 'cmdb-views', 'catalog-costs', 'catalog-activity', 'forwarding-overview']) {
        void client.invalidateQueries({ queryKey: [key] })
      }
      void client.invalidateQueries({ queryKey: ['service-cis', org.id] })
      void client.invalidateQueries({ queryKey: ['service-costs', org.id] })
      setEditor(null)
    },
  })

  function edit(form: Editor) {
    mutation.reset()
    if (form.kind === 'entry') {
      const item = form.value
      setName(item?.name ?? '')
      setCode(item?.code ?? '')
      setTeam(item?.team_id ?? (form.level === 'products' ? form.parentId : '') ?? '')
      setProduct(item?.product_id ?? (form.level === 'applications' ? form.parentId : '') ?? '')
      setApplication(item?.application_id ?? (form.level === 'services' ? form.parentId : '') ?? '')
      setEnumChanges({})
      setSystem(item?.system_name ?? '')
      setServiceClass(item?.service_class || 'standard')
    }
    const deployments = form.kind === 'bind' ? data?.deployments.filter(d => d.catalog_service_id === form.service.id) : []
    setDeployment(deployments?.length === 1 && !deployments[0].is_default ? deployments[0].id : '')
    setCi('')
    setService('')
    setEditor(form)
  }

  function deploymentName(d: Deployment) {
    return d.is_default ? t('catalog.defaultDeployment') : d.display_name || d.name
  }

  if (query.isPending || query.isError) return <ReportQueryState query={query} errorMessage={t(topologyError(query.error,'catalog.loadFailed','catalog.loadFailed'))}>{null}</ReportQueryState>
  if (!data) return <p role="alert">{t('catalog.loadFailed')}</p>
  const { teams, products = [], applications = [], services, deployments, can_edit_deployments: writable } = data
  const unmapped = deployments.filter(d => !d.catalog_service_id)
  const level = editor?.kind === 'entry' ? editor.level : undefined
  const formTitle = editor?.kind === 'delete' ? t('catalog.deleteTitle', { name: editor.value.name })
    : editor?.kind === 'map' ? t('catalog.assignDeployment')
    : editor?.kind === 'bind' ? t('catalog.bind')
    : editor?.kind === 'entry' ? t(catalogLabels[editor.level][editor.value ? 'edit' : 'new']) : ''
  const missingValue = level && (!name.trim() || (level === 'products' && (!code.trim() || !team))
    || (level === 'applications' && (!code.trim() || !product)))
  const disabled = mutation.isPending || Boolean(missingValue) || (editor?.kind === 'bind' && !ci) || (editor?.kind === 'map' && !service)

  return (
    <div className="space-y-6">
      <header className="page-header"><div>
        <h1 className="page-title">{t('catalog.title')}</h1>
        <p className="page-description">{org.workspace?.name || org.name}</p>
      </div></header>
      <PageTabs value={catalogView ? 'catalog' : 'topology'} tabs={[{value:'topology',label:t('business.topology')},{value:'catalog',label:t('business.manage')}]}
        onValueChange={view => {const next=new URLSearchParams(params); next.set('view',view); next.delete('service'); setParams(next)}}/>
      {catalogView ? <>
      {data.can_edit_catalog && <BusinessEnumSettings key={org.id} orgId={org.id}/>}
      <CatalogHierarchy org={org.id} data={data}/>
      <CatalogDirectory key={location.key} initialService={params.get('service')} enumFields={enums.data?.fields ?? []} data={data} edit={edit} openDeployment={openDeployment} />
      {unmapped.length > 0 && <section className="panel p-4" id="unmapped-deployments">
        <h2 className="panel-title">{t('catalog.unassigned')}</h2>
        <ul>{unmapped.map(d => <li className={'mt-2 flex flex-wrap justify-between gap-2 text-sm '+(params.get('deployment')===d.id?'bg-accent-soft rounded p-2':'')} key={d.id}>
          <button className="text-accent" ref={el=>{ if (el && params.get('deployment')===d.id) el.scrollIntoView?.({block:'nearest'}) }} onClick={() => openDeployment(d, writable)}>{deploymentName(d)}</button>
          {writable && <Button disabled={!services.length} onClick={() => edit({ kind: 'map', deployment: d })}>{t('catalog.assignDeployment')}</Button>}
        </li>)}</ul>
      </section>}
      </> : <BusinessTopology key={org.id} org={org} data={data}/>}
      {editor && <Modal title={formTitle} onClose={() => { if (!mutation.isPending) setEditor(null) }}>
        <form className="space-y-4" onSubmit={e => { e.preventDefault(); if (!disabled) mutation.mutate(editor) }}>
          {level && <Input label={t('catalog.name')} name="name" id="catalog-name" className="w-full" maxLength={160} required value={name} onChange={e => setName(e.target.value)} />}
          {level && level !== 'teams' && <Input label={t('catalog.code')} name="code" id="catalog-code" maxLength={160} className="w-full"
            required={level === 'services' ? undefined : true} value={code} onChange={e => setCode(e.target.value)} />}
          {level === 'applications' && <SelectField label={t('catalog.product')} name="product_id" required value={product} onValueChange={setProduct}
            items={[{ value: '', label: '—' }, ...products.map(item => ({ value: item.id, label: catalogLabel(item) }))]} />}
          {level === 'services' && <SelectField label={t('catalog.application')} name="application_id" value={application} onValueChange={setApplication}
            items={[{ value: '', label: t('catalog.unassignedTeam') }, ...applications.map(item => ({ value: item.id, label: catalogLabel(item) }))]} />}
          {level === 'services' && <SelectField label={t('network.class')} value={serviceClass} onValueChange={setServiceClass} items={['critical','standard','support'].map(value=>({value,label:t('network.class.'+value)}))}/>}
          {editor.kind==='entry' && level==='services' && <ReportQueryState query={enums}>
            {enums.data?.fields?.map(f=>{
              const stored=editor.value?.enum_values?.[f.key]
              const original=typeof stored === 'string' ? stored : ''
              const current=Object.prototype.hasOwnProperty.call(enumChanges,f.key) ? enumChanges[f.key] || '' : original
              return <SelectField key={f.key} name={'enum-'+f.key} label={f.label} value={current}
                items={[{value:'',label:t('enum.unset')},...f.choices.map(c=>({value:c.code,label:c.label}))]}
                onValueChange={code=>setEnumChanges(changes=>{
                  const next={...changes}
                  if(code===original)delete next[f.key]
                  else next[f.key]=code||null
                  return next
                })}/>
            })}
          </ReportQueryState>}
          {level === 'services' && !application && <Input label={t('catalog.system')} id="catalog-system" name="system_name" className="w-full" maxLength={160}
            value={system} onChange={e => setSystem(e.target.value)} />}
          {(level === 'products' || (level === 'services' && !application)) && <SelectField
            label={t('catalog.department')} id="catalog-team" name="team_id" required={level === 'products' ? true : undefined} value={team} onValueChange={setTeam}
            items={[{ value: '', label: t('catalog.unassignedTeam') }, ...teams.map(item => ({ value: item.id, label: item.name }))]} />}
          {editor.kind === 'bind' && <>
            <SelectField label={t('ws.deployments')} id="catalog-deployment" name="deployment_id"
              value={deployment} onValueChange={setDeployment}
              items={[
                { value: '', label: t('catalog.defaultDeployment') },
                ...deployments.filter(d => d.catalog_service_id === editor.service.id && !d.is_default).map(d => ({ value: d.id, label: deploymentName(d) })),
              ]} />
            <CiPicker orgId={org.id} excludeIds={[]} value={ci} onChange={setCi} placeholder={t('services.selectCiPlaceholder')} />
          </>}
          {editor.kind === 'map' && <SelectField label={t('catalog.services')} id="catalog-service" name="service_id" required value={service} onValueChange={setService}
            items={[{ value: '', label: '—' }, ...services.map(item => ({ value: item.id, label: catalogLabel(item) }))]} />}
          {editor.kind === 'delete' && <p className="text-sm text-secondary">{t('catalog.deleteHint')}</p>}
          {mutation.error && <p role="alert" className="text-sm text-danger">
            {isAxiosError(mutation.error) && mutation.error.response?.status === 409 ? t('catalog.conflict') : t('catalog.saveFailed')}
          </p>}
          <div className="flex justify-end gap-2">
            <Button type="button" disabled={mutation.isPending} onClick={() => setEditor(null)}>{t('common.cancel')}</Button>
            <Button variant={editor.kind === 'delete' ? 'destructive' : 'primary'} type="submit" disabled={disabled}>
              {editor.kind === 'delete' ? t('common.delete') : t('common.save')}
            </Button>
          </div>
        </form>
      </Modal>}
    </div>
  )
}
