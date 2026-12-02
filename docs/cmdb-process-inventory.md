# 主机监听进程采集

每台主机使用独立的 Ed25519 密钥。采集器在 Linux 主机本地读取当前网络命名空间的 TCP 监听、未连接 UDP 端口、进程 ID 和可执行文件名。需要 Python 3.9+、Python 的 cryptography 包和对相应 /proc 条目的读权限。采集范围受主机命名空间和运行身份限制，隔离的网络命名空间需独立覆盖。采集器在本地输出报告，由运维人员或已有上报系统提交。报告中的每条监听记录只包含可执行文件名、协议、监听地址、端口和进程 ID。命令行参数、环境变量和可执行文件的完整路径不会写入报告。签名用于验证来源和完整性，报告内容仍可读取。请妥善保管私钥和报告文件。

```sh
umask 077
openssl genpkey -algorithm Ed25519 -out observer.pem
python3 scripts/cmdb_process_report.py --key observer.pem --public-key
python3 scripts/cmdb_process_report.py --key observer.pem --org "$ORG_ID" --ci "$HOST_CI_ID" > listeners.json
```

在「服务模板 → 主机采集」选择当前环境的云主机、物理服务器或 Kubernetes 节点，登记公钥，上传签名报告。如需自动化上报，可使用具备当前环境 CMDB 写权限的 API 身份向 `POST /api/v1/orgs/{org_id}/cis/{ci_id}/process-observations` 提交同一 JSON 文件。

第三方采集器应对 UTF-8 JSON 原始字节签名，分别用标准 Base64 编码原始字节和 64 字节 Ed25519 签名，生成字段 payload_b64 与 signature_b64。被签名的对象包含 schema（整数 1）、org_id、ci_id、report_id（三项 UUID）、observed_at（带时区时间）、complete（布尔值）、listeners（数组）。每项监听记录包含 binary（可执行文件名）、protocol（tcp 或 udp）、address（IPv4 或 IPv6）、port（1–65535）和 pid（正整数）。无法覆盖所有预期进程时设 complete=false。服务器校验环境、CI、签名、报告 ID 与时间。完全相同报告可重传，更换公钥后新报告须使用新密钥。服务端接受的 `payload_b64` 长度上限为 1,000,000 字节。

在服务模板编辑期望进程，保存草稿，发布版本并应用给环境部署。业务拓扑的部署节点显示最近 24 小时的签名证据与期望配置的对比。完整报告可判定缺失或监听偏差，部分上报可以确认匹配但不能证明缺失。部署通过直接绑定的主机生成实例。未上报、已过期和未部署分别显示。

实例使用部署 ID、主机 CI ID 与模板进程标识组成稳定身份。多个部署在共享主机上配置相同监听时，各自的期望实例可以匹配同一条主机证据。定位具体系统进程可核对报告时间、主机、监听地址和 PID。
