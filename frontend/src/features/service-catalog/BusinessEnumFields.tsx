import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { isAxiosError } from 'axios'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import api from '../../lib/api'
import { NativeDialog } from '../../components/shared/NativeDialog'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { attributeError } from '../cmdb/AttributeFields'

export interface BusinessEnumChoice {
  code: string
  label: string
}
export interface BusinessEnumField {
  key: string
  label: string
  choices: BusinessEnumChoice[]
}
interface Definitions {
  version: number
  fields: BusinessEnumField[]
  can_edit: boolean
}

export function useBusinessEnums(orgId: string, enabled = true) {
  return useQuery({
    queryKey: ['catalog-enum-fields', orgId],
    enabled,
    queryFn: async ({ signal }) =>
      (await api.get<{ data: Definitions }>(`/orgs/${orgId}/catalog/enum-fields`, { signal })).data.data,
  })
}

interface Editor {
  base: Definitions
  field?: BusinessEnumField
  remove?: boolean
}
const keyPattern = /^[a-z][a-z0-9_-]{0,63}$/
const inputPattern = '[a-z][a-z0-9_\\-]{0,63}'

function DefinitionDialog({ orgId, editor, close }: { orgId: string; editor: Editor; close: () => void }) {
  const { t } = useTranslation()
  const client = useQueryClient()
  const { base, field, remove } = editor
  const [key, setKey] = useState(field?.key ?? '')
  const [label, setLabel] = useState(field?.label ?? '')
  const [choices, setChoices] = useState(() =>
    (field?.choices ?? [{ code: '', label: '' }]).map((option, id) => ({ ...option, id })),
  )
  const [validation, setValidation] = useState('')
  const mutation = useMutation({
    mutationFn: async (fields: BusinessEnumField[]) =>
      (
        await api.put<{ data: Definitions }>(`/orgs/${orgId}/catalog/enum-fields`, {
          version: base.version,
          fields,
        })
      ).data.data,
    onSuccess: (result) => {
      client.setQueryData(['catalog-enum-fields', orgId], result)
      for (const cache of [
        'catalog-enum-fields',
        'workspace-catalog',
        'business-set-members',
        'business-set-preview',
      ]) {
        void client.invalidateQueries({ queryKey: [cache] })
      }
      close()
    },
    onError: (error) => {
      if (isAxiosError(error) && error.response?.status === 409)
        void client.invalidateQueries({ queryKey: ['catalog-enum-fields', orgId] })
    },
  })
  function submit() {
    if (remove) {
      mutation.mutate(base.fields.filter((f) => f.key !== field?.key))
      return
    }
    const draft = {
      key: key.trim(),
      label: label.trim(),
      choices: choices.map((c) => ({ code: c.code.trim(), label: c.label.trim() })),
    }
    if (!keyPattern.test(draft.key) || draft.choices.some((c) => !keyPattern.test(c.code))) {
      setValidation(t('enum.keyHint'))
      return
    }
    if (!draft.label || !draft.choices.length || draft.choices.some((c) => !c.label)) {
      setValidation(t('enum.required'))
      return
    }
    if (
      base.fields.some((f) => f.key === draft.key && f.key !== field?.key) ||
      new Set(draft.choices.map((c) => c.code)).size !== draft.choices.length
    ) {
      setValidation(t('enum.duplicate'))
      return
    }
    setValidation('')
    mutation.mutate(field ? base.fields.map((f) => (f.key === field.key ? draft : f)) : [...base.fields, draft])
  }
  function updateOption(id: number, change: Partial<BusinessEnumChoice>) {
    setChoices((current) => current.map((c) => (c.id === id ? { ...c, ...change } : c)))
  }
  const title = remove
    ? t('enum.delete', { name: field?.label })
    : field
      ? t('enum.edit', { name: field.label })
      : t('enum.add')
  return (
    <NativeDialog label={title} className="items-center justify-center" onClose={close}>
      <div className="dialog-panel mx-3 w-full max-w-xl p-4">
        <h2 className="panel-title mb-4">{title}</h2>
        <form
          className="space-y-4"
          aria-label={title}
          onSubmit={(e) => {
            e.preventDefault()
            if (!mutation.isPending) submit()
          }}
        >
          {remove ? (
            <p>{t('enum.deleteHint', { name: field?.label })}</p>
          ) : (
            <>
              <Input
                label={t('enum.key')}
                name="field-key"
                required
                readOnly={!!field}
                pattern={inputPattern}
                maxLength={64}
                value={key}
                onChange={(e) => setKey(e.target.value)}
              />
              <p className="text-xs text-muted">{t('enum.keyHint')}</p>
              <Input
                label={t('enum.label')}
                name="field-label"
                maxLength={160}
                required
                value={label}
                onChange={(e) => setLabel(e.target.value)}
              />
              <fieldset className="grid gap-2">
                <legend className="mb-2 font-medium">{t('enum.options')}</legend>
                {choices.map((choice, index) => (
                  <div key={choice.id} className="grid items-end gap-2 sm:grid-cols-[1fr_1fr_auto]">
                    <Input
                      name={`code-${choice.id}`}
                      label={t('enum.optionCode')}
                      pattern={inputPattern}
                      maxLength={64}
                      required
                      value={choice.code}
                      onChange={(e) => updateOption(choice.id, { code: e.target.value })}
                    />
                    <Input
                      maxLength={160}
                      name={`label-${choice.id}`}
                      label={t('enum.optionLabel')}
                      required
                      value={choice.label}
                      onChange={(e) => updateOption(choice.id, { label: e.target.value })}
                    />
                    <Button
                      type="button"
                      size="sm"
                      variant="ghost"
                      aria-label={t('enum.removeOption', { name: choice.label || index + 1 })}
                      onClick={() => setChoices((items) => items.filter((c) => c.id !== choice.id))}
                    >
                      {t('common.delete')}
                    </Button>
                  </div>
                ))}
                <Button
                  type="button"
                  className="justify-self-start"
                  disabled={choices.length >= 128}
                  onClick={() =>
                    setChoices((items) => [
                      ...items,
                      { id: Math.max(-1, ...items.map((c) => c.id)) + 1, code: '', label: '' },
                    ])
                  }
                >
                  {t('enum.addOption')}
                </Button>
              </fieldset>
            </>
          )}
          {validation && (
            <p role="alert" className="text-sm text-danger">
              {validation}
            </p>
          )}
          {mutation.isError && (
            <div role="alert" className="text-sm text-danger">
              <p>{attributeError(mutation.error, t('catalog.saveFailed'))}</p>
              {isAxiosError(mutation.error) && mutation.error.response?.status === 409 && (
                <p>{t('enum.conflict')}</p>
              )}
            </div>
          )}
          <div className="flex justify-end gap-2">
            <Button type="button" disabled={mutation.isPending} onClick={close}>
              {t('common.cancel')}
            </Button>
            <Button type="submit" variant={remove ? 'destructive' : 'primary'} disabled={mutation.isPending}>
              {t(remove ? 'common.delete' : 'common.save')}
            </Button>
          </div>
        </form>
      </div>
    </NativeDialog>
  )
}

export function BusinessEnumSettings({ orgId }: { orgId: string }) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const [editor, setEditor] = useState<Editor | null>(null)
  const q = useBusinessEnums(orgId, open)
  const data = q.data
  return (
    <details className="panel" onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary className="cursor-pointer p-3 font-medium">{t('enum.fields')}</summary>
      {open && (
        <ReportQueryState query={q}>
          <div className="grid gap-3 px-3 pb-3">
            {data && (
              <>
                <ul className="divide-y divide-edge">
                  {data.fields.map((f) => (
                    <li key={f.key} className="flex flex-wrap items-center justify-between gap-3 py-2">
                      <div>
                        <p className="font-medium">
                          {f.label} <code className="text-xs text-muted">{f.key}</code>
                        </p>
                        <p className="text-sm text-secondary">{f.choices.map((c) => c.label).join(' · ')}</p>
                      </div>
                      {data.can_edit && (
                        <div className="flex gap-2">
                          <Button
                            type="button"
                            size="sm"
                            aria-label={t('enum.edit', { name: f.label })}
                            onClick={() => setEditor({ base: data, field: f })}
                          >
                            {t('common.edit')}
                          </Button>
                          <Button
                            type="button"
                            size="sm"
                            variant="secondary-destructive"
                            aria-label={t('enum.delete', { name: f.label })}
                            onClick={() => setEditor({ base: data, field: f, remove: true })}
                          >
                            {t('common.delete')}
                          </Button>
                        </div>
                      )}
                    </li>
                  ))}
                </ul>
                {!data.fields.length && <p className="text-sm text-muted">{t('enum.empty')}</p>}
                {data.can_edit && (
                  <Button
                    type="button"
                    className="justify-self-start"
                    disabled={data.fields.length >= 64}
                    onClick={() => setEditor({ base: data })}
                  >
                    {t('enum.add')}
                  </Button>
                )}
                {data.can_edit && editor && (
                  <DefinitionDialog orgId={orgId} editor={editor} close={() => setEditor(null)} />
                )}
              </>
            )}
          </div>
        </ReportQueryState>
      )}
    </details>
  )
}
