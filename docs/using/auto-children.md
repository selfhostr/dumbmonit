# Child monitors of hypervisors and clusters

A Proxmox VE cluster, a vCenter, a Kubernetes cluster or a NAS already tells DumbMonit about its
nodes and guests. Turn on **child monitors** on that monitor and DumbMonit creates a monitor for each of them,
each one under the right parent: the cluster, then the node, then the virtual machine or container
that runs on it. When a node goes down, its guests stay quiet: their alerts are suppressed by
dependency, and only the node alerts.

Child monitors are off by default and set per monitor. Nothing is created before you turn them on,
and the preview shows exactly what a sync will create, link, update or remove.

## What creates what

| Parent monitor | Children |
|---|---|
| Proxmox VE | Nodes of the cluster, then their virtual machines and LXC containers under the node that runs them |
| VMware vSphere | ESXi hosts, then their virtual machines under the host that runs them |
| Kubernetes / k3s | Nodes |
| XCP-ng, Hyper-V, Nutanix | Virtual machines |
| Agent | Virtual machines of the machine's libvirt |
| Synology | Virtual machines of Virtual Machine Manager and containers of Container Manager |
| TrueNAS | Virtual machines that start with the NAS, and apps |
| Unraid | Virtual machines and Docker containers |

For an agent or a NAS, the card appears only when there are guests.

A parent that knows a single node *is* that node: it creates no node monitor, and its guests go
straight under it, as on the [topology map](topology.md).

A created child is a **ping** monitor of the guest's address: the address the hypervisor reports
(Proxmox guest agent or container interfaces, cloud-init or container configuration, VMware Tools,
XCP-ng guest tools, Hyper-V integration services, Nutanix, `virsh domifaddr` on a libvirt host),
or, for a guest without one, the address a [scheduled network scan](discovery.md) found for its MAC
address (Proxmox VE, Synology virtual machines). A node is pinged by its host name, completed with the domain of the parent's address
(`pve2` under `https://pve1.lab.lan:8006` becomes `pve2.lab.lan`). A parent probed through a relay
agent gives its children the same relay. A guest with no address and no existing monitor is left
aside, and the preview says why: a stopped guest, a guest without its tools, or a NAS container,
which shares the address of the NAS, is only linked to a monitor that already watches it.

## Never a duplicate

Before creating anything, DumbMonit looks for a monitor that already watches the same machine, and
**links** it instead: it moves under the right parent and keeps everything else (checks, history,
notifications). It looks, from the surest to the broadest:

1. the **MAC address**: a monitor with a `mac` tag equal to one of the guest's MAC addresses;
2. the **IP address**: any monitor (ping, HTTP, TCP, SNMP…) whose address is the guest's address.
   When several monitors share it, the agent, then the ping, then another machine check represents
   the machine;
3. the **agent** installed in the guest, by the host name it reports;
4. the **machine name**: a machine monitor (agent, ping, SNMP, firewall, NAS…) with the same name, or
   whose address is that host name. A website or a TCP service is never matched by name alone.

When several different monitors could be the guest, nothing is done and the preview says so. When
the monitor found is the parent itself (a vCenter appliance running in its own cluster), or above
it (the virtual firewall the cluster is reached through), it is not linked: that would make a loop.

Every child is recorded under a stable **origin key**, unique in the database: the cluster and the
VMID for Proxmox VE (`proxmox/cluster=lab/guest/100`), the parent and the name elsewhere
(`vsphere/target=12/vm/web01`, `unraid/target=7/container/plex`). So:

- two syncs at the same time, a restart in the middle of a sync, or a sync repeated every five
  minutes never create a second monitor;
- two Proxmox monitors of the same cluster (one per node) see the same keys: each guest has one
  monitor, kept by the first parent that found it;
- a VM that **migrates** to another node, or that vMotion moves to another ESXi host, keeps its
  monitor; only its parent changes. Right after the move, both hosts are still in the last
  half-hour of metrics: the most recent one wins;
- a VM recreated under another VMID with the same address takes over the monitor of the old one.

## Rules

| Rule | Effect |
|---|---|
| Nodes, virtual machines, containers | The kinds of children to create |
| Only names matching | Name patterns, separated by commas, with `*` and `?`, any case. Empty: every name |
| Skip names matching | Patterns left out; they win over the names above |
| Only guests tagged | Hypervisor tags (Proxmox VE tags); a guest needs one of them. Nodes are not filtered |
| Only guests that are running | A stopped guest is not taken. A guest already monitored keeps its monitor when it stops |
| Remove after (days) | Delay before a child that disappeared is removed (1 to 365, 7 by default) |
| Folder | Folder of the created monitors; empty: the parent's folder |

Try rules in the preview before saving them: the preview uses the rules as typed.

## When a child disappears

A child that the hypervisor no longer reports, or that no longer matches the rules, is **marked**:

- a monitor created by DumbMonit is paused at once, its alerts cleared without notification;
- after the delay, it is deleted;
- a monitor that existed before and was linked is never deleted, only unlinked after the delay.

A child that comes back before the delay gets the same monitor back, resumed. Nothing is ever marked
while the parent publishes nothing (unreachable, metrics unavailable): an outage of the hypervisor
does not make its guests disappear.

A child monitor you delete by hand is not created again. Its name, address and parent follow the
hypervisor until you change them yourself: a parent, name or address you set by hand is kept.

## Sync

Once on, every parent is synced every five minutes, and at once with **Sync now**. **Turn off** stops
the sync and keeps the monitors already created; deleting the parent keeps them too, without a
parent.

The settings and the known children, with their origin keys, are part of the
[backup](../install/backup.md).

## API

| Route | |
|---|---|
| `GET /api/targets/{id}/auto-children` | Settings, last sync, number of children |
| `PUT /api/targets/{id}/auto-children` | `{"enabled": true, "rules": {…}}` |
| `POST /api/targets/{id}/auto-children/preview` | The plan, without writing anything; `{"rules": {…}}` to try rules |
| `POST /api/targets/{id}/auto-children/sync` | Sync now and say what was done |

Writes need an admin, or a custom role with *Manage monitors*.
