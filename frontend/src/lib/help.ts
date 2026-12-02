import { productRoutes, routeForPath } from '../app/routeCatalog'

export const helpArticles = [
  { id: 'start', sections: ['workspace', 'connect', 'permissions', 'review'], links: ['/cloud-accounts', '/data-flow', '/billing-import'] },
  { id: 'cmdb', sections: ['model', 'discover', 'govern', 'gateway'], links: ['/ci-types', '/cmdb', '/ci-import', '/services', '/compliance'] },
  { id: 'finops', sections: ['import', 'currency', 'explorer', 'map', 'analyze'], links: ['/billing-import', '/expenses', '/cost-map', '/pools', '/recommendations', '/object-storage'] },
  { id: 'data-flow', sections: ['identity', 'coverage', 'freshness'], links: ['/data-flow', '/cloud-accounts', '/billing-import'] },
  { id: 'allocation', sections: ['pool', 'center', 'conflict'], links: ['/showback', '/cost-centers', '/services', '/rules'] },
  { id: 'service-cost', sections: ['basis', 'prepaid', 'ack', 'coverage'], links: ['/services', '/billing-import', '/data-flow'] },
  { id: 'rightsizing', sections: ['scope', 'estimates', 'metrics', 'currency'], links: ['/k8s-rightsizing', '/cloud-accounts', '/settings'] },
  { id: 'troubleshooting', sections: ['empty', 'failed', 'difference'], links: ['/data-flow', '/billing-import', '/settings'] },
] as const

export const helpLinkLabels: Record<string, string> = Object.fromEntries(
  productRoutes.map((route) => [route.path, route.labelKey]),
)

export function helpForPath(path: string) {
  return routeForPath(path)?.help ?? 'start'
}
