import type { ReactNode } from 'react'
import { Button } from '@cloudflare/kumo/components/button'
import { Boxes, ChartNoAxesCombined, CircleCheck, Moon, Sun } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import Brand from './Brand'
import LanguageToggle from './LanguageToggle'
import { useThemeStore } from '../store/themeStore'

const productFeatures = [
  { icon: ChartNoAxesCombined, title: 'design.authCost', description: 'design.authCostBody' },
  { icon: Boxes, title: 'design.authAssets', description: 'design.authAssetsBody' },
  { icon: CircleCheck, title: 'design.authAction', description: 'design.authActionBody' },
]

export default function AuthShell({ children, showProductOverview = false }: {
  children: ReactNode
  showProductOverview?: boolean
}) {
  const { t } = useTranslation()
  const { theme, toggleTheme } = useThemeStore()
  const form = <main className="auth-form-area">{children}</main>

  return (
    <div className="auth-layout">
      <header className="auth-header">
        <Brand />
        <div className="flex items-center gap-1">
          <LanguageToggle />
          <Button variant="ghost" shape="square" onClick={toggleTheme}
            aria-label={t(theme === 'dark' ? 'header.themeToLight' : 'header.themeToDark')}>
            {theme === 'dark' ? <Sun size={17} /> : <Moon size={17} />}
          </Button>
        </div>
      </header>
      {showProductOverview ? (
        <div className="auth-login-content">
          <aside className="panel min-w-0" aria-labelledby="auth-product-title">
            <div className="px-5 py-4 lg:px-6 lg:py-6">
              <h2 id="auth-product-title" className="page-title">
                {t('design.authTitle')}
              </h2>
              <p className="page-description">{t('design.authBody')}</p>
            </div>
            <ul role="list" className="hidden divide-y divide-edge border-t border-edge lg:grid">
              {productFeatures.map(({ icon: Icon, title, description }) => (
                <li key={title} className="flex items-start gap-3 px-6 py-4">
                  <span className="grid size-9 shrink-0 place-items-center rounded-md border border-edge bg-subtle text-secondary">
                    <Icon size={18} aria-hidden="true" />
                  </span>
                  <div>
                    <p className="text-sm font-medium text-primary">{t(title)}</p>
                    <p className="panel-caption">{t(description)}</p>
                  </div>
                </li>
              ))}
            </ul>
          </aside>
          {form}
        </div>
      ) : form}
    </div>
  )
}
