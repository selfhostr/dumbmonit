# Java applications (JMX)

DumbMonit has no JMX client of its own: JMX is a Java-only protocol (RMI), and
the standard way to read it from outside the JVM is the Prometheus
[JMX exporter](https://github.com/prometheus/jmx_exporter). It turns the
JVM's MBeans — heap, garbage collection, threads, and the application's own
beans (Tomcat, Kafka, Cassandra, ActiveMQ, Jetty, WildFly…) — into a
`/metrics` page that a **Prometheus exporter** monitor reads on every check.
Nothing else is needed: no Prometheus server, no plugin in DumbMonit.

The examples below use jmx_exporter 1.7.0, the current release at the time of
writing; take the latest from the project's releases page.

## Network ports to open

From the DumbMonit server (or its relay agent) to the Java host:

| Port | Protocol | Purpose |
|---|---|---|
| 9404 | TCP | Metrics page of the exporter (HTTP; the port is yours to choose) |

The JMX port itself (RMI) never has to be opened to DumbMonit.

## Setup: the Java agent (recommended)

The agent runs inside the JVM, reads the MBeans locally and serves them over
HTTP. It sees everything the application registers and needs no JMX remote
access.

1. Download `jmx_prometheus_javaagent-1.7.0.jar` from the
   [releases](https://github.com/prometheus/jmx_exporter/releases) next to the
   application, and write a configuration, `jmx-exporter.yaml`:

    ```yaml
    lowercaseOutputName: true
    lowercaseOutputLabelNames: true
    # Every MBean attribute that is a number; narrow it later with rules.
    rules:
      - pattern: ".*"
    ```

2. Start the JVM with the agent, the port and the configuration:

    ```bash
    java -javaagent:/opt/jmx/jmx_prometheus_javaagent-1.7.0.jar=9404:/opt/jmx/jmx-exporter.yaml \
         -jar app.jar
    ```

    Write `127.0.0.1:9404:` (or a LAN address) instead of `9404:` to choose
    the interface it listens on. For an application you do not start
    yourself, the same option goes in `JAVA_TOOL_OPTIONS` (Docker, systemd) or
    in the server's own variable: `CATALINA_OPTS` for Tomcat, `KAFKA_OPTS` for
    Kafka, `JVM_OPTS` for Cassandra.

3. Check that the page answers from the DumbMonit host:

    ```bash
    curl http://app.lan:9404/metrics
    ```

4. In DumbMonit, add a **Prometheus exporter** monitor: the host as address,
   exporter `custom`, port `9404`. To keep the number of series down, set
   **Keep only** to `^(jvm_|process_|jmx_)` and add the prefixes of the beans
   you care about (`tomcat_`, `kafka_`, `cassandra_`…).

In a container, mount the jar and the configuration and pass the option in
the environment:

```yaml
services:
  app:
    image: eclipse-temurin:21-jre
    volumes:
      - ./jmx:/opt/jmx:ro
    environment:
      JAVA_TOOL_OPTIONS: >-
        -javaagent:/opt/jmx/jmx_prometheus_javaagent-1.7.0.jar=9404:/opt/jmx/jmx-exporter.yaml
    ports:
      - "9404:9404"
```

## Setup: the standalone exporter

When the JVM cannot be restarted with an agent but already exposes JMX remote
(`-Dcom.sun.management.jmxremote.port=5555`), run the standalone exporter next
to it. It connects to the JMX port and serves the same page; it sees the
application's MBeans but fewer JVM details than the agent.

```yaml
# jmx-standalone.yaml
hostPort: 127.0.0.1:5555
lowercaseOutputName: true
lowercaseOutputLabelNames: true
rules:
  - pattern: ".*"
```

```bash
java -jar jmx_prometheus_standalone-1.7.0.jar 9404 jmx-standalone.yaml
```

Keep the JMX remote port bound to `127.0.0.1` (or protect it with its own
authentication and TLS): unauthenticated JMX gives control of the JVM.

## What it stores

Every series of the page is stored as `dumbmonit_<name>`, like any exporter
(see [Prometheus exporter](../devices/prometheus.md)). With the agent, the JVM
series include:

| Metric | What |
|---|---|
| `jvm_memory_used_bytes`, `jvm_memory_max_bytes` | Heap and non-heap memory (`area` label) |
| `jvm_gc_collection_seconds_count`, `jvm_gc_collection_seconds_sum` | Garbage collections and time spent in them, per collector (`gc`) |
| `jvm_threads_current`, `jvm_threads_deadlocked` | Live threads, threads in a deadlock |
| `process_cpu_seconds_total`, `process_open_fds` | CPU used by the JVM, open files |
| `jmx_scrape_error` | 1 when reading the MBeans failed |

Names depend on the exporter version and on your rules: check your
`/metrics` page before writing a rule.

## Alert ideas

Threshold rules in **Alerts → Rules**:

- Heap above 90 % for 10 minutes (needs a maximum heap, `-Xmx`):
  `dumbmonit_jvm_memory_used_bytes{area="heap"} / dumbmonit_jvm_memory_max_bytes{area="heap"} * 100 > 90`
- More than a fifth of the time spent collecting garbage:
  `sum by (target) (rate(dumbmonit_jvm_gc_collection_seconds_sum[5m])) > 0.2`
- A deadlock: `dumbmonit_jvm_threads_deadlocked > 0`
- The exporter can no longer read the MBeans: `dumbmonit_jmx_scrape_error > 0`

The monitor itself goes down when the page stops answering, which is how a JVM
that crashed or hangs shows up first.

## Writing rules for your MBeans

The `.*` rule exports every numeric attribute under a generated name. To get
stable names and labels, replace it with rules that match the beans you watch;
the project ships ready-made configurations for Tomcat, Kafka, Cassandra,
ActiveMQ, WildFly and others in its `examples` folder, which are a good start.
Each rule turns a bean pattern into a name, a type and labels, for example
for Tomcat's request processors:

```yaml
rules:
  - pattern: 'Catalina<type=GlobalRequestProcessor, name="([^"]+)"><>(requestCount|errorCount|bytesSent):'
    name: tomcat_$2_total
    labels:
      port: "$1"
    type: COUNTER
```
