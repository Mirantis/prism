# Run on Kubernetes

The Helm chart installs one agent: a pod, a volume at `/home/node` for its
data, and a Service with port 3003 (Web UI and API) and port 3004
([webhooks](webhooks.md)).
A NetworkPolicy refuses all traffic to the pod from other pods, because the
runtime has no sign-in of its own. It takes effect on clusters whose network
plugin enforces NetworkPolicies.

- **Chart:** `oci://ghcr.io/mirantis/charts/prism`
- **Version:** each chart version runs the image of the same
  [release](docker.md), so `--version 2026.12.3123947` runs
  `ghcr.io/mirantis/prism:v2026.12.3123947`.

## Install

Put the agent's environment variables in a Secret, then install the chart:

```bash
kubectl create namespace prism
kubectl --namespace prism create secret generic prism-env \
  --from-literal=AWS_BEARER_TOKEN_BEDROCK=<your-key>
helm install prism oci://ghcr.io/mirantis/charts/prism \
  --namespace prism --set existingSecret=prism-env
```

Each key of the Secret becomes an environment variable of the agent. See
**[Configuration](configuration.md)** for the variables.

Open the Web UI from your machine:

```bash
kubectl --namespace prism port-forward svc/prism 3003:3003
```

Then browse to <http://localhost:3003>. To use the
**[terminal UI](terminal-ui.md)** in the pod, run
`kubectl --namespace prism exec -it prism-0 -- prism`.

## Values

| Value | Purpose | Default |
|-------|---------|---------|
| `existingSecret` | Secret whose keys become the agent's environment variables | none |
| `image.repository` | Image to run | `ghcr.io/mirantis/prism` |
| `image.tag` | Image tag | the chart's release |
| `persistence.size` | Size of the `/home/node` volume | `20Gi` |
| `persistence.storageClass` | Storage class of the volume | the cluster's default |
| `resources` | CPU and memory requests and limits | none |

Kubernetes refuses a change to `persistence.size` after the first install. To
grow the volume, resize the `home-<release>-0` PersistentVolumeClaim itself.

## Reach it from outside the cluster

The Web UI has no sign-in of its own. Before you expose port 3003 with an
Ingress or a load balancer, put an authenticating proxy in front of it; see
[Who can reach the runtime](configuration.md#who-can-reach-the-runtime). Expose
port 3004 to your webhook senders when you use [webhooks](webhooks.md).

The chart's NetworkPolicy refuses that traffic until you admit it. To let the
proxy, the Ingress controller or your webhook senders reach the pod, add a
NetworkPolicy that admits them.

## Update and remove

`helm upgrade prism oci://ghcr.io/mirantis/charts/prism --namespace prism`
moves the agent to the newest release. The agent keeps its state on the volume
and continues the work it was doing.

`helm uninstall` keeps the volume. A new install with the same release name in
the same namespace uses it again. To delete the agent's data, delete the
`home-<release>-0` PersistentVolumeClaim.
