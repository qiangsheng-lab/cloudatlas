import { hashKey, type QueryKey } from '@tanstack/react-query'

/** Reuse a snapshot only while the query family and its access scope still match. */
export function retainQueryData(scope: QueryKey) {
  const scopeHash = hashKey(scope)
  return <T>(previous: T | undefined, query?: { queryKey: QueryKey }): T | undefined =>
    query && scope.length > 0 && hashKey(query.queryKey.slice(0, scope.length)) === scopeHash
      ? previous : undefined
}
