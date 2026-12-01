import { AppWindow, Archive, Blocks, Box, Boxes, Cloud, Container, Cpu, Database, FolderTree, Globe, HardDrive, Layers, Network, Server, Waypoints } from 'lucide-react'
import type { ModelEdge, ModelType } from '../../lib/modelTopology'

export type Family = 'service' | 'compute' | 'container' | 'storage' | 'database' | 'other'
export interface DiagramNode { id: string; name: string; icon?: string; family?: Family; subtitle?: string }
export interface DiagramEdge { id: string; source: string; target: string; label: string; directed?: boolean; detail?: string; count?: number; channel?: string }
export interface Diagram { nodes: DiagramNode[]; edges: DiagramEdge[]; focus?: string; layout: 'global' | 'path' | 'neighbors' }

export interface RecordedGroup {
  channel: 'association' | 'parent' | 'service'
  relation: string
  kind: string
  label: string
  directed: boolean
  source: string
  target: string
  count: number
}
export interface RecordedOverview { services: number; nodes: ModelType[]; groups: RecordedGroup[] }
export interface EndpointPair { id: string; source_id: string; source_name: string; target_id: string; target_name: string }

export const typeIcons = {
  services: AppWindow, k8s_cluster: Network, k8s_namespace: FolderTree, k8s_workload: Boxes,
  k8s_pod: Box, k8s_node: Server, cloud_instance: Cpu, cloud_bucket: Archive, cloud_ip: Globe,
  cloud_vpc: Network, cloud_lb: Waypoints, cloud_rds: Database, cloud_snapshot: Layers, cloud_volume: HardDrive,
  on_prem_server: Server, reserved_instance: Cloud, savings_plan: Cloud, redis_instance: Database,
  mongodb_instance: Database, mse_cluster: Blocks, nas_filesystem: HardDrive, maxcompute_project: Database,
}
export function nodeIcon(name?: string) { return typeIcons[name as keyof typeof typeIcons] ?? Container }
export function typeFamily(type: ModelType): Family {
  switch (type.classification) {
    case 'container': return 'container'
    case 'cloud_storage': return 'storage'
    case 'cloud_database': case 'cloud_analytics': return 'database'
    case 'cloud_compute': case 'cloud_network': case 'cloud_middleware': return 'compute'
    default: return 'other'
  }
}

export const groupId = (g: RecordedGroup) => JSON.stringify([g.channel, g.source, g.target, g.relation])
export type OverviewEdge = DiagramEdge & { recorded?: RecordedGroup; model?: ModelEdge }
