"""Place a delayed TCP/UDP loopback link between one official client and Oxide."""
import asyncio
import sys

LOOPBACK = "127.0.0.1"
DELAY = 0.090


class Link(asyncio.DatagramProtocol):
    def __init__(self, server):
        self.server = server
        self.client = None
        self.count = [0, 0]
        self.lost = [0, 0]
        self.out_of_order = [0, 0]
        self.highest = [0, 0]
        self.fragments = 0

    def connection_made(self, transport):
        self.transport = transport

    def datagram_received(self, payload, addr):
        down = addr == self.server
        if not down:
            if self.client and self.client != addr:
                return
            self.client = addr
        destination = self.client if down else self.server
        if destination is None:
            return
        delay = DELAY
        # Small ArcNet endpoint registration and keepalives only see latency.
        serial = 0
        if len(payload) > 8:
            self.count[down] += 1
            serial = self.count[down]
            if serial % 5 == 0:
                self.lost[down] += 1
                return
            if serial % 3 == 1:
                delay += 0.180
        asyncio.get_running_loop().call_later(
            delay, self.deliver, payload, destination, down, serial
        )

    def deliver(self, payload, destination, down, serial):
        if serial:
            self.out_of_order[down] += serial < self.highest[down]
            self.highest[down] = max(self.highest[down], serial)
        self.transport.sendto(payload, destination)

    async def tcp(self, reader, writer):
        upstream, server = await asyncio.open_connection(*self.server)

        async def forward(source, destination):
            while data := await source.read(65536):
                await asyncio.sleep(DELAY)
                # Split both length prefixes and payloads while the server
                # sends its regular snapshots. Preserve TCP ordering.
                if source is reader and len(data) > 4 and self.fragments < 6:
                    cut = (1, 4)[self.fragments % 2]
                    destination.write(data[:cut])
                    await destination.drain()
                    await asyncio.sleep(0.065)
                    self.fragments += 1
                    data = data[cut:]
                destination.write(data)
                await destination.drain()

        tasks = [asyncio.create_task(forward(reader, server)),
                 asyncio.create_task(forward(upstream, writer))]
        try:
            await asyncio.wait(tasks, return_when=asyncio.FIRST_COMPLETED)
        finally:
            for task in tasks:
                task.cancel()
            await asyncio.gather(*tasks, return_exceptions=True)
            server.close()
            writer.close()

    def check(self):
        if self.fragments < 3:
            raise RuntimeError(f"insufficient fragmented TCP writes: {self.fragments}")
        print(f"TCP writes split={self.fragments} gap_ms=65")
        for idx, name in enumerate(("client", "server")):
            print(f"link from={name} packets={self.count[idx]} lost={self.lost[idx]}"
                  f" reordered={self.out_of_order[idx]} delay_ms={int(DELAY * 1000)}")
            if min(self.lost[idx], self.out_of_order[idx]) < 3:
                raise RuntimeError(f"insufficient UDP loss or reordering from {name}")


async def run(server_port, command):
    link = Link((LOOPBACK, int(server_port)))
    async with await asyncio.start_server(link.tcp, LOOPBACK, 0) as stream:
        port = stream.sockets[0].getsockname()[1]
        udp, _ = await asyncio.get_running_loop().create_datagram_endpoint(
            lambda: link, local_addr=(LOOPBACK, port)
        )
        try:
            client = await asyncio.create_subprocess_exec(*command, str(port))
            try:
                if await asyncio.wait_for(client.wait(), timeout=60):
                    raise RuntimeError("handoff client failed")
            finally:
                if client.returncode is None:
                    client.kill()
                    await client.wait()
        finally:
            udp.close()
    link.check()


if __name__ == "__main__":
    asyncio.run(run(sys.argv[1], sys.argv[2:]))
