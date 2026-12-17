#!/usr/bin/env python3
"""Check SiriBridge on this Mac. Never print addresses or read a device secret."""
import argparse
import http.client
import ipaddress
import json
import re
import signal
import socket
import ssl
import subprocess
import sys
from time import monotonic, sleep

CLI = "/Applications/Tailscale.app/Contents/MacOS/Tailscale"
PORT = 17841


class CheckError(Exception):
    """A short, address-free message suitable for display."""


def tailscale(*args):
    output = subprocess.run([CLI, *args, "--json"], check=True, capture_output=True, timeout=10)
    return json.loads(output.stdout)


def private_origin(status, serve):
    if status.get("BackendState") != "Running" or not status.get("Self", {}).get("Online"):
        raise CheckError("Mac 上的 Tailscale 未连接。")
    host = status["Self"]["DNSName"].rstrip(".").lower()
    if not re.fullmatch(r"(?:[a-z0-9-]+\.){2,}ts\.net", host):
        raise CheckError("没有找到本机私网名称。")
    addresses = [ipaddress.ip_address(v) for v in status["Self"]["TailscaleIPs"]]
    ipv4 = next((a for a in addresses if a in ipaddress.ip_network("100.64.0.0/10")), None)
    if not ipv4:
        raise CheckError("没有找到本机 Tailscale IPv4。")
    if any((serve.get("AllowFunnel") or {}).values()):
        raise CheckError("检测到 Funnel，请检查服务的公开范围。")
    if "443" not in (serve.get("TCP") or {}):
        raise CheckError("本工具仅适用于 Tailscale Serve 的默认 HTTPS 端口 443。")
    return host, str(ipv4)


def read(server):
    try:
        server.request("GET", "/health", headers={"Connection": "close"})
        response = server.getresponse()
        if response.status != 200:
            return None
        obj = json.loads(response.read(1024))
        if isinstance(obj, dict) and obj.get("service") == "SiriBridge":
            return obj.get("instance")
    finally:
        server.close()


class FixedAddress(http.client.HTTPSConnection):
    """Connect to the tailnet IP while retaining the HTTPS hostname and verification."""
    def __init__(self, host, address):
        super().__init__(host, timeout=4, context=ssl.create_default_context())
        self.address = address

    def connect(self):
        sock = socket.create_connection((self.address, self.port), self.timeout)
        self.sock = self._context.wrap_socket(sock, server_hostname=self.host)


def deadline(_signum, _frame):
    raise TimeoutError()


def sample(connect, instance):
    start = monotonic()
    # Include name resolution and TLS setup in the wall clock budget on macOS.
    signal.setitimer(signal.ITIMER_REAL, 4)
    try:
        return round((monotonic() - start) * 1000) if read(connect()) == instance else "服务不匹配"
    except TimeoutError:
        return "超时"
    except socket.gaierror:
        return "域名解析失败"
    except ssl.SSLError:
        return "TLS 异常"
    except (OSError, ValueError, http.client.HTTPException):
        return "其他错误"
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)


def summarize(label, results):
    times = sorted(x for x in results if isinstance(x, int))
    errors = sorted({x for x in results if isinstance(x, str)})
    summary = f"{label}  {len(times)}/{len(results)}"
    if times:
        summary += f"，中位 {times[(len(times)-1)//2]} 毫秒，最长 {max(times)} 毫秒"
    for error in errors:
        summary += f"，{error} {results.count(error)} 次"
    print(summary, flush=True)
    return len(times)


def compare(host, address, instance, count):
    dns, fixed = [], []
    signal.signal(signal.SIGALRM, deadline)
    for i in range(count):
        dns.append(sample(lambda: http.client.HTTPSConnection(host, timeout=4), instance))
        fixed.append(sample(lambda: FixedAddress(host, address), instance))
        if not isinstance(dns[-1], int) or not isinstance(fixed[-1], int):
            print(f"第 {i+1} 轮  域名 {dns[-1]}，固定 IPv4 {fixed[-1]}（数字为毫秒）", flush=True)
        elif (i + 1) % 5 == 0:
            print(f"进度  {i+1}/{count}", flush=True)
        if i + 1 < count:
            sleep(0.8)
    return summarize("按私网域名访问", dns), summarize("按私网 IPv4 访问", fixed)


def rules(host, ipv4):
    return (
        "#!name=SiriBridge IPv4\n"
        "#!desc=只为这台 Mac 指定 Tailscale 私网地址，可单独停用。\n"
        "#!system=ios\n\n"
        f"[Rule]\nDOMAIN,{host},TAILSCALE\nIP-CIDR,{ipv4}/32,TAILSCALE,no-resolve\n\n"
        f"[Host]\n{host} = {ipv4}\n"
    )


def main(check_only, count):
    print("SiriBridge · 本机私网检查")
    instance = read(http.client.HTTPConnection("127.0.0.1", PORT, timeout=4))
    if not isinstance(instance, str) or len(instance) != 36:
        raise CheckError("请先在这台 Mac 上启动 SiriBridge。")
    host, address = private_origin(tailscale("status"), tailscale("serve", "status"))
    print("本机服务可用，以下两种方式均检查证书和服务实例。")
    dns, direct = compare(host, address, instance, count)
    if direct != count:
        print("私网 IPv4 未通过连续检查。请先检查 Tailscale Serve 与证书。")
        return 1
    print("本机域名解析可能不稳定。" if dns != count else "两条本机路径均正常。手机端的隧道仍需单独验证。")
    if not check_only and sys.stdin.isatty():
        print("可选对照会把当前 Mac 的私网域名和 IPv4 写入剪贴板。请勿分享。")
        if input("要复制 Shadowrocket 临时路由模块正文，请输入 y 并回车。直接回车跳过。 ").strip().lower() == "y":
            subprocess.run(["/usr/bin/pbcopy"], input=rules(host, address).encode(), check=True)
            print("已复制。仅粘贴到本人手机的新建模块中。测试后停用该临时模块即可撤销。")
    return 0 if dns == count else 1


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="在 Mac 本机验证 SiriBridge 私网服务。")
    parser.add_argument("--check", action="store_true", help="只检查连接，不询问是否复制路由。")
    try:
        parser.add_argument("--repeat", type=int, default=30, help="每条路径检查次数，默认 30，最多 100。")
        args = parser.parse_args()
        if not 1 <= args.repeat <= 100:
            parser.error("次数需要介于 1 和 100。")
        sys.exit(main(args.check, args.repeat))
    except (KeyboardInterrupt, EOFError):
        sys.exit(1)
    except CheckError as error:
        print(error)
        sys.exit(1)
    except (OSError, KeyError, TypeError, ValueError, subprocess.SubprocessError, http.client.HTTPException):
        print("检查未完成，请确认本机已运行 SiriBridge 和官网独立版 Tailscale。")
        sys.exit(1)
