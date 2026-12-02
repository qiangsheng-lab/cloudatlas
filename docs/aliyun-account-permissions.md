# 阿里云账号接入与权限配置

CloudAtlas 的阿里云连接分别用于资源发现、账单导入和 ACK 指标采集。先确定每个连接对应的阿里云账号、CloudAtlas 工作区或独立组织、扫描地域和需要启用的采集能力，再按能力授权。

## 配置采集身份

1. 在目标阿里云账号中创建专用于 CloudAtlas 的 RAM 身份。预发和生产使用各自的连接和凭证，按部署范围接入对应的工作区或独立组织。长期 AccessKey 场景使用仅开启 API 访问的 RAM 用户。
2. 从业务所需的读取操作开始。为资源清单、账单和 ACK 分别管理策略，按实际 API 支持的资源范围收紧授权。账单授权是操作级的，资源组和 CloudAtlas 界面的筛选条件都无法限制凭证在阿里云侧可读的账单范围。需要在云端隔离预发与生产账单时，按阿里云账号划分。
3. 在 CloudAtlas 的目标工作区打开 **云账号 → 添加账号**，选择 **阿里云**，为连接取易于区分的名称，填写 AccessKey ID 和 AccessKey Secret。有 STS 临时凭证时一并填写 Security Token。
4. 填写默认地域和需要扫描的地域。默认地域为 `cn-hangzhou`，未指定扫描列表时以默认地域扫描区域性资产。OSS Bucket 和 ACK 集群列表通过账号级接口获取，这些请求的可见范围由 RAM 授权决定。
5. 由有权创建连接的成员保存后，在账号行依次执行 **测试** 和 **同步**。测试调用 ECS 的 `DescribeRegions`。账单、各产品资产和 ACK 指标需要分别验收。

CloudAtlas 加密保存凭证。固定 AccessKey 按组织要求轮转，更新连接后重跑其实际采集任务，确认新凭证可用再停用旧密钥。使用 STS 时，须在到期前更新整套临时凭证，角色扮演及凭证续期由接入方负责。密钥和 kubeconfig 应通过受控渠道传递，工单中使用脱敏信息。

参考 [RAM 最小权限与权限诊断](https://help.aliyun.com/zh/ram/user-guide/grant-permissions-to-the-ram-user)、[账单授权范围](https://help.aliyun.com/zh/user-center/ram-policies-for-billing-management) 和 [AccessKey 轮转](https://help.aliyun.com/zh/ram/user-guide/rotate-accesskey-pairs-of-ram-users)。

## 按能力授权

| 能力 | 当前调用及授权范围 |
| --- | --- |
| 连接测试与基础资产 | 连接测试用 `ecs:DescribeRegions`。按使用的产品授权实例和网络读操作。当前清单会调用 ECS `DescribeInstances`、`DescribeDisks`、`DescribeSnapshots`，VPC `DescribeVpcs`、`DescribeEipAddresses`，RDS `DescribeDBInstances`，CLB `DescribeLoadBalancers`，以及 ALB 和 NLB 的 `ListLoadBalancers`。CLB 默认后端还读取 `DescribeLoadBalancerAttribute`。分别验收资源列表和关联明细。[RAM 授权说明](https://help.aliyun.com/zh/ram/user-guide/grant-permissions-to-the-ram-user) |
| OSS 桶清单 | `oss:ListBuckets` 用于枚举桶。导入对象清单时，按厂商清单生成和读取流程授权所需的源桶、清单目标桶及前缀。[ListBuckets 授权](https://help.aliyun.com/zh/oss/developer-reference/listbuckets) · [对象存储清单](object-storage.md) |
| 基础账单 | 日账单调用 `ListConsumeSummary`，对应 `bss:DescribeBill`。确认当前凭证的默认账单范围覆盖目标账号。如使用托管只读策略，核对其当前版本是否包含此操作。[费用与成本授权信息](https://help.aliyun.com/zh/user-center/developer-reference/api-bssopenapi-2023-09-30-ram) |
| OSS 桶分账 | 在阿里云费用与成本侧开通分账明细。CloudAtlas 通过 STS `GetCallerIdentity` 确认归属账号，并用同一项 `bss:DescribeBill` 权限读取该账号的 `ListSplitSummary`。分别核对消费汇总和桶级分账。[费用与成本授权信息](https://help.aliyun.com/zh/user-center/developer-reference/api-bssopenapi-2023-09-30-ram) · [GetCallerIdentity](https://help.aliyun.com/zh/ram/developer-reference/api-sts-2015-04-01-getcalleridentity) |
| 包年包月摊销 | 在阿里云费用与成本侧开通摊销成本，并授权 `bssapi:DescribeCostBill` 读取实例月摊销。首次开通、月中更新及最终出账时间以阿里云说明为准。[实例月摊销 API](https://help.aliyun.com/zh/user-center/developer-reference/api-bssopenapi-2017-12-14-describeinstanceamortizedcostbyamortizationperiod) |
| 订单期间回补 | `GetOrders` 对应 `bssapi:QueryOrders`，`GetOrderDetail` 对应 `bss:DescribeOrderDetail`。需要通过订单佐证服务期时再授予这两项读取权限。CloudAtlas 检查资源归属、金额和币种等证据后才使用对应期间。[费用与成本授权信息](https://help.aliyun.com/zh/user-center/developer-reference/api-bssopenapi-2023-09-30-ram) |
| ACK 与规格优化 | 授权列出目标账号下的 ACK 集群。采集集群内数据时，按目标集群授权 `cs:DescribeClusterUserKubeconfig`，并配置集群内 Kubernetes RBAC。见下节。[ACK 权限模型](https://help.aliyun.com/en/ack/ack-managed-and-ack-dedicated/user-guide/best-practices-of-authorization) |
| 转发证据与扩展资产 | 需要附加证据时，在连接中启用 **采集负载均衡转发配置**，再逐项授权 ENI、CLB 后端组以及 ALB、NLB 服务器组及成员的查询。扩展资产开关会增加 MSE、Redis / Tair、Quick BI、MaxCompute、MongoDB 和 NAS 的发现调用，按所用产品核对读取权限。 |

可单独创建以下基础账单策略，再与资源读取策略组合。该账单操作使用 `Resource: "*"`，策略主体及其账单范围应与目标账号匹配。只有接入场景需要时才启用摊销和订单权限。

参考 [ListConsumeSummary 授权](https://help.aliyun.com/zh/user-center/developer-reference/api-bssopenapi-2023-09-30-listconsumesummary)。

```json
{
  "Version": "1",
  "Statement": [
    {
      "Effect": "Allow",
      "Action": "bss:DescribeBill",
      "Resource": "*"
    }
  ]
}
```

资产读取与账单分析使用只读策略。部署了 ECS 自动启停等会修改云资源的操作时，单独评审其动作、适用账号和资源范围，再对承担该职责的连接授权。

## ACK 的授权与指标

CloudAtlas 从 ACK API 获取集群列表及目标集群的用户 kubeconfig，并用返回的 API Server 地址读取集群。逐层检查。

1. **阿里云 RAM。** 允许集群枚举。获取 kubeconfig 使用 `cs:DescribeClusterUserKubeconfig`，按目标集群 ARN 限定。CloudAtlas 请求 `/clusters` 和 `/k8s/{ClusterId}/user_config`。如枚举请求被拒，从实际请求的诊断结果核对当前 API 授权。

   参考 [获取用户 kubeconfig 的资源粒度](https://help.aliyun.com/zh/ack/ack-managed-and-ack-dedicated/developer-reference/api-cs-2015-12-15-describeclusteruserkubeconfig)。
2. **网络。** 从 CloudAtlas 后端验证 kubeconfig 返回的地址可达，检查 DNS、路由、防火墙和 ACK API Server 访问控制。在可达网络中部署采集端并保留 TLS 校验。
3. **Kubernetes RBAC。** 对 kubeconfig 对应身份授予所需的 `list` 权限。节点需要集群级读取。工作负载采集会读取 Pod、ReplicaSet、Deployment、StatefulSet、DaemonSet、Job、CronJob 和 `metrics.k8s.io` 的 Pod metrics。ACK 自动采集遍历集群的工作负载，工作负载权限需覆盖实际集合请求。采用专用只读权限，按接入场景核对集群与命名空间范围。
4. **指标。** 即使集群已出现在资产清单，仍需检查 Metrics API 有实际样本，随后在 **K8s 规格优化** 确认集群、观测天数和预计节省。指标接口不可用或采样时间不足时，节省估算可能缺失。直接 Kubernetes 连接若限制了命名空间，则用该命名空间验收工作负载指标。

可用已获授权的采集身份检查当前权限。多环境场景应分别检查每个目标集群。

```bash
kubectl --kubeconfig "$ACK_READONLY_KUBECONFIG" auth can-i list nodes
kubectl --kubeconfig "$ACK_READONLY_KUBECONFIG" auth can-i list deployments.apps --all-namespaces
kubectl --kubeconfig "$ACK_READONLY_KUBECONFIG" auth can-i list pods.metrics.k8s.io --all-namespaces
kubectl --kubeconfig "$ACK_READONLY_KUBECONFIG" get --raw /apis/metrics.k8s.io/v1beta1/pods
```

## 验收与排查

在 **云账号** 检查同步结果，在 **账单导入** 对同一个连接发起短日期范围的导入，然后在 **数据链路** 或 **成本浏览器** 对照账号、账期、费用条目和资产匹配情况。需要检查包年包月或 ACK 成本时，在 **服务** 的成本明细中分别核对已入账费用、服务期间费用、归属证据及覆盖缺口。

| 现象 | 核对步骤 |
| --- | --- |
| 测试失败 | 核对凭证、STS 到期时间和 ECS `DescribeRegions` 权限。记录错误码及 Request ID，在 RAM **权限诊断** 定位被拒绝的动作。 |
| 测试成功，资产只同步了一部分 | 按同步任务列出的产品与地域逐项核对 API 权限和扫描范围。某一产品没有资产与接口读取失败是不同状态。 |
| 有资产，账单为空或拉取报错 | 检查目标组织与云账号、日期、默认账单范围及 `bss:DescribeBill` 权限。涉及企业财务管理时，核对付款方与实际资源账号的可见关系。 |
| 账单已导入，服务期间费用偏低 | 检查 CI 与账单资源 ID 的对应关系、摊销服务的开通和更新时间、订单期间证据，以及服务归属和汇率。账单导入成功时也应核对任务 API 的 `result.subscription_costs`，其中记录独立的摊销补采结果。 |
| 已看到 ACK 集群，规格优化没有估算 | 检查 kubeconfig 权限、API Server 连通性、集群 RBAC、Metrics API 和采样天数。只有显示币种换算异常时，再检查集群所属组织的汇率。 |

跨账号排查时，记录工作区、组织、连接名称、地域、API 动作、错误码和 Request ID。提交能定位问题的脱敏证据。

参考 [用户指南](user-guide.md) 和 [RAM 权限诊断](https://help.aliyun.com/zh/ram/user-guide/grant-permissions-to-the-ram-user)。
