# API at a glance (4)

| `Settings` | the namespace, the release's instance label, the worker, the container the commands run in (`run`), the exec client program, where `adam-exec` and the tools are in the pod, the time to be ready, the idle timeout, the sweep interval, the environment `adam-kube-exec` is started with, the image prefixes a repository may name (`RUN_POD_REPOSITORY_IMAGES`, empty: none), and the `workspace` image the deployment pins by digest (`RUN_POD_WORKSPACE_IMAGE`, `None`: none); `Settings::new(namespace, instance, worker)` has the defaults |
