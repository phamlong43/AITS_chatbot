"""Run one command on the DGX over SSH and pipe stdin/stdout as raw bytes — a drop-in for `ssh <host> <cmd>`
when key-based login is not set up. Used as the transport of `aic sync ssh://...` (see ai-core README).

  DGX_PASS=... python dgx_exec.py "<remote command>"

Env: DGX_HOST (default 10.10.4.33), DGX_USER (default aiadmin), DGX_PASS (required, never stored).
"""
import os
import sys
import threading

import paramiko


def main() -> int:
    if len(sys.argv) < 2:
        print("usage: dgx_exec.py <remote command>", file=sys.stderr)
        return 2
    cmd = " ".join(sys.argv[1:])
    client = paramiko.SSHClient()
    client.set_missing_host_key_policy(paramiko.AutoAddPolicy())
    client.connect(
        os.environ.get("DGX_HOST", "10.10.4.33"),
        username=os.environ.get("DGX_USER", "aiadmin"),
        password=os.environ["DGX_PASS"],
        timeout=30,
        allow_agent=False,
        look_for_keys=False,
    )
    transport = client.get_transport()
    transport.set_keepalive(30)
    transport.window_size = 2**27
    chan = transport.open_session(window_size=2**27, max_packet_size=2**15)
    chan.exec_command(cmd)

    def pump_stdin():
        try:
            while True:
                data = sys.stdin.buffer.read1(1 << 16) if hasattr(sys.stdin.buffer, "read1") else sys.stdin.buffer.read(1 << 16)
                if not data:
                    break
                chan.sendall(data)
        finally:
            chan.shutdown_write()

    def pump_stderr():
        while True:
            data = chan.recv_stderr(1 << 16)
            if not data:
                break
            sys.stderr.buffer.write(data)
            sys.stderr.buffer.flush()

    threading.Thread(target=pump_stdin, daemon=True).start()
    err_thread = threading.Thread(target=pump_stderr, daemon=True)
    err_thread.start()
    out = sys.stdout.buffer
    while True:
        data = chan.recv(1 << 20)
        if not data:
            break
        out.write(data)
    out.flush()
    err_thread.join(timeout=5)
    code = chan.recv_exit_status()
    client.close()
    return code


if __name__ == "__main__":
    sys.exit(main())
