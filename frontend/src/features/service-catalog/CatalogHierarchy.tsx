import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import api from '../../lib/api'
import { newUuid } from '../../lib/uuid'
import { SelectField } from '../../components/shared/SelectField'
import { MutationStatus } from './ProcessInventory'
import type { Boundary, CatalogData, Hierarchy } from './types'

const boundaries: Boundary[] = ['team_product', 'product_application', 'application_service']
const empty: Hierarchy = { version: 0, levels: [], nodes: [], placements: [] }
function Edit({ org, data }: { org: string; data: CatalogData }) {
  const { t } = useTranslation(),
    client = useQueryClient(),
    [h, set] = useState(data.hierarchy ?? empty)
  const [boundary, choose] = useState<Boundary>('application_service'),
    [level, setLevel] = useState(''),
    [anchor, setAnchor] = useState(''),
    [parent, setParent] = useState(''),
    [node, setNode] = useState('')
  const [levelName, setLevelName] = useState(''),
    [nodeName, setNodeName] = useState(''),
    [child, setChild] = useState('')
  const levels = h.levels.filter((l) => l.boundary === boundary),
    current = levels.find((l) => l.id === level),
    prev = levels[levels.findIndex((l) => l.id === level) - 1]
  const anchors =
    boundary === 'team_product'
      ? data.teams
      : boundary === 'product_application'
        ? (data.products ?? [])
        : (data.applications ?? [])
  const children =
    boundary === 'team_product'
      ? (data.products ?? []).filter((p) => p.team_id === anchor)
      : boundary === 'product_application'
        ? (data.applications ?? []).filter((a) => a.product_id === anchor)
        : data.services.filter((s) => s.application_id === anchor)
  const possible = h.nodes.filter((n) => n.anchor_id === anchor && n.level_id === level),
    currentNode = possible.find((n) => n.id === node)
  const options = (a: { id: string; name: string }[]) => [
    { value: '', label: t('ops.choose') },
    ...a.map((n) => ({ value: n.id, label: n.name })),
  ]
  function dropNodes(ids: Set<string>) {
    // Removing a group lifts its canonical children back to their original catalog parent.
    for (let n = 0; n < h.levels.length; n++)
      for (const row of h.nodes) if (row.parent_id && ids.has(row.parent_id)) ids.add(row.id)
    return {
      nodes: h.nodes.filter((n) => !ids.has(n.id)),
      placements: h.placements.filter((p) => !ids.has(p.node_id)),
    }
  }
  const save = useMutation({
    mutationFn: () => api.put('/orgs/' + org + '/catalog/hierarchy', h),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: ['workspace-catalog'] })
      void client.invalidateQueries({ queryKey: ['cmdb-perspective-subjects'] })
      void client.invalidateQueries({ queryKey: ['cmdb-dependencies'] })
    },
  })
  return (
    <div className="space-y-4">
      <p className="panel-caption">{t('ops.hierarchyHint')}</p>
      <SelectField
        label={t('ops.boundary')}
        value={boundary}
        items={boundaries.map((value) => ({ value, label: t('ops.' + value) }))}
        onValueChange={(v) => {
          choose(v as Boundary)
          setLevel('')
          setAnchor('')
          setNode('')
          setParent('')
          setChild('')
        }}
      />
      <ol className="space-y-1">
        {levels.map((l, i) => (
          <li className="flex items-center gap-2" key={l.id}>
            <span>
              {i + 1}. {l.name}
            </span>
            {i === levels.length - 1 && (
              <Button
                size="sm"
                onClick={() => {
                  set({
                    ...h,
                    levels: h.levels.filter((x) => x.id !== l.id),
                    ...dropNodes(new Set(h.nodes.filter((n) => n.level_id === l.id).map((n) => n.id))),
                  })
                  if (level === l.id) {
                    setLevel('')
                    setNode('')
                  }
                }}
              >
                {t('ops.removeLevel')}
              </Button>
            )}
          </li>
        ))}
      </ol>
      <form
        className="flex flex-wrap items-end gap-2"
        onSubmit={(e) => {
          e.preventDefault()
          const id = newUuid()
          set({ ...h, levels: [...h.levels, { id, name: levelName.trim(), boundary }] })
          setLevel(id)
          setNode('')
          setParent('')
          setLevelName('')
        }}
      >
        <Input
          label={t('ops.levelName')}
          value={levelName}
          maxLength={160}
          required
          onChange={(e) => setLevelName(e.target.value)}
        />
        <Button type="submit">{t('ops.addLevel')}</Button>
      </form>
      {levels.length > 0 && (
        <>
          <SelectField
            label={t('ops.level')}
            value={level}
            items={options(levels)}
            onValueChange={(v) => {
              setLevel(v)
              setParent('')
              setNode('')
            }}
          />
          {current && (
            <>
              <Input
                maxLength={160}
                label={t('ops.renameLevel')}
                value={current.name}
                onChange={(e) =>
                  set({
                    ...h,
                    levels: h.levels.map((l) => (l.id === current.id ? { ...l, name: e.target.value } : l)),
                  })
                }
              />
              <SelectField
                label={t('ops.anchor')}
                value={anchor}
                items={options(anchors)}
                onValueChange={(v) => {
                  setAnchor(v)
                  setParent('')
                  setNode('')
                  setChild('')
                }}
              />
              {anchor && (
                <>
                  {prev && (
                    <SelectField
                      label={t('ops.parentNode')}
                      value={parent}
                      items={options(h.nodes.filter((n) => n.anchor_id === anchor && n.level_id === prev.id))}
                      onValueChange={setParent}
                    />
                  )}
                  <form
                    className="flex flex-wrap items-end gap-2"
                    onSubmit={(e) => {
                      e.preventDefault()
                      const id = newUuid()
                      set({
                        ...h,
                        nodes: [
                          ...h.nodes,
                          {
                            id,
                            level_id: level,
                            anchor_id: anchor,
                            parent_id: parent || null,
                            name: nodeName.trim(),
                          },
                        ],
                      })
                      setNodeName('')
                      setNode(id)
                    }}
                  >
                    <Input
                      required
                      label={t('ops.nodeName')}
                      value={nodeName}
                      maxLength={160}
                      onChange={(e) => setNodeName(e.target.value)}
                    />
                    <Button disabled={Boolean(prev && !parent)} type="submit">
                      {t('ops.addNode')}
                    </Button>
                  </form>
                  <SelectField
                    label={t('ops.node')}
                    value={node}
                    items={options(possible)}
                    onValueChange={setNode}
                  />
                  {currentNode && (
                    <>
                      {prev && (
                        <SelectField
                          label={t('ops.moveGroup')}
                          value={currentNode.parent_id}
                          items={options(h.nodes.filter((n) => n.anchor_id === anchor && n.level_id === prev.id))}
                          onValueChange={(v) => {
                            if (v)
                              set({ ...h, nodes: h.nodes.map((n) => (n.id === node ? { ...n, parent_id: v } : n)) })
                          }}
                        />
                      )}
                      <Input
                        label={t('ops.nodeName')}
                        value={currentNode.name}
                        onChange={(e) =>
                          set({
                            ...h,
                            nodes: h.nodes.map((n) => (n.id === node ? { ...n, name: e.target.value } : n)),
                          })
                        }
                      />
                      <Button
                        size="sm"
                        onClick={() => {
                          set({ ...h, ...dropNodes(new Set([node])) })
                          setNode('')
                        }}
                      >
                        {t('ops.removeNode')}
                      </Button>
                      <ul>
                        {h.placements
                          .filter((p) => p.node_id === node)
                          .map((p) => (
                            <li key={p.child_id}>
                              {children.find((c) => c.id === p.child_id)?.name}{' '}
                              <Button
                                size="sm"
                                onClick={() =>
                                  set({ ...h, placements: h.placements.filter((other) => other !== p) })
                                }
                              >
                                {t('ops.unplace')}
                              </Button>
                            </li>
                          ))}
                      </ul>
                      <SelectField
                        label={t('ops.child')}
                        value={child}
                        items={options(children)}
                        onValueChange={setChild}
                      />
                      <Button
                        disabled={!child}
                        onClick={() => {
                          set({
                            ...h,
                            placements: [
                              ...h.placements.filter((p) => p.child_id !== child),
                              { node_id: node, child_id: child },
                            ],
                          })
                          setChild('')
                        }}
                      >
                        {t('ops.place')}
                      </Button>
                    </>
                  )}
                </>
              )}
            </>
          )}
        </>
      )}
      <div>
        <Button variant="primary" disabled={save.isPending} onClick={() => save.mutate()}>
          {t('ops.saveHierarchy')}
        </Button>
      </div>
      <MutationStatus error={save.isError} success={save.isSuccess} />
    </div>
  )
}
export function CatalogHierarchy({ org, data }: { org: string; data: CatalogData }) {
  const { t } = useTranslation(),
    [open, setOpen] = useState(false)
  if (!data.can_edit_catalog) return null
  return (
    <details className="panel p-4" open={open} onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>{t('ops.hierarchy')}</summary>
      {open && <Edit key={data.hierarchy?.version ?? 0} org={org} data={data} />}
    </details>
  )
}
