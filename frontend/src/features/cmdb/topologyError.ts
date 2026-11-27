import { isAxiosError } from 'axios'

export function topologyError(error: unknown, missing = 'perspective.missing', fallback = 'perspective.loadFailed') {
  if (!isAxiosError(error)) return fallback
  switch (error.response?.status) {
    case 403: return 'business.forbidden'
    case 404: return missing
    case 503: return error.response?.data?.error?.code === 'TOPOLOGY_QUERY_TIMEOUT' ? 'business.timeout' : fallback
    default: return fallback
  }
}
