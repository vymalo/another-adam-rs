# Teardown, and the idle timeout (3)

A repository's variables (`containerEnv` and `remoteEnv`, ADR 0052) are added to the `env` of the run container, after the
template's own, when the pod is made. `Environment::set_variables` refuses the whole set when a name collides, ignoring case.
A name collides when the template has it or the run environment reserves it. It also collides when the coder sets it for each
command (`GIT_CONFIG_*`, and the two names `adam-exec` reads). It also refuses any set when the template takes variables from
a ConfigMap (`envFrom`), because its names are the cluster's. The pod records the names in the `adam.vymalo.com/repository-env`
annotation and a digest of names and values in `adam.vymalo.com/repository-env-digest`. No annotation holds a value, so
`ensure` makes the pod again when the digest differs from the run's choice, and `kubectl describe` shows names only. The
image annotation holds the image itself, because an image is not a secret. A restarted coder adopts the pod it finds and
knows no values at first. At the run's next tool call it reads its setup record. It then tells the environment the image and the
variables again, from the repository's file, which must have the recorded digest. A pod it makes later then has them. The
