# Docker — an Ardoise Editor plugin

Docker and Docker Compose in [Ardoise Editor](https://github.com/ardoise-editor/ardoise), after the Docker tool window of the JetBrains IDEs. It drives the `docker` command: what your shell sees (contexts, `DOCKER_HOST`, remote engines) is what the plugin sees.

## The panel

A tree of the **Compose** projects (project → service → container), the other **containers**, the **images**, **volumes** and **networks**, with a filter and the choice of the Docker context. It follows `docker events`. A right click on a row gives its actions.

- **Containers**: new (`run` or `create`: ports, volumes, variables, network, restart policy…), start, stop, restart, pause, kill, remove, logs, shell (as the user or as root), a command of your own, attach, save as an image.
- **Images**: pull, push, tag, run, layers, save to and load from an archive, remove.
- **Volumes and networks**: create, inspect, remove; browse what a volume holds (below); connect a container to a network or disconnect it.
- **Registries**: see below.
- **Compose**: up, up with a build, up and watch, `watch`, recreate, start, stop, restart, logs, pull, build, scale, down (with or without the volumes and the built images), and the **profiles** to start (`--profile`, kept per project).
- **Builders** (`docker buildx`): the list with the driver, status and platforms; make one (`docker-container`, `kubernetes`, platforms…), use, inspect, clear its cache, remove; **Bake** a `docker-bake.hcl` (target, `--set`, `--load`, `--push`, `--print`).
- **Contexts**: use one, make one (`ssh://user@host`, `tcp://…`, `unix://…`), remove one.

A click on a container opens its tab: information (ports, networks, mounts, variables), **files**, processes, **live statistics** (CPU and memory curves of the last minutes, sampled every few seconds while the panel or the tab is shown: *Preferences › Plugins › Docker*, 0 turns it off), the **changes** of its file system (`docker diff`) and the whole `inspect`. A network opens on a **drawing** of its containers (their address, which are running, the other networks they join).

The tree says when a healthcheck is **healthy**, **starting** or **unhealthy** (on a service and a project too, the worst one), and the editor is told when a container becomes unhealthy and when it recovers.

More on a container: **open a published port in the browser** (the host is that of the engine: `localhost`, or the host of an `ssh://`/`tcp://` context) or copy its URL, **rename**, **update** the limits of a running one (restart policy, memory, CPUs, processes), **export** its file system to a tar. An image can be **scanned** for vulnerabilities (Docker Scout when `docker scout` is there, else Trivy).

### Databases

A container of a PostgreSQL, MySQL or MariaDB image (official variables read from the container) gives: a **SQL shell** (`psql` / `mysql` in the container; the password is read inside the container from its own variable, so it is on no command line), **Copy the connection URL** and **Save the connection as .env** (`DATABASE_URL=…`), to paste or import in the Database plugin. The port must be published. Plugins can't call each other: the hand-off is the URL.

## The files of a container

Browse its folders; open a file in the editor (saving it writes it back, keeping its owner and rights); make files and folders, rename, delete (several rows at once), copy from this machine and download — as the user of the image or as root. Listing and changing files needs a running container with `sh` (not a distroless image); downloading and copying in work on a stopped one too.

## What a volume holds

A click on a volume opens its files, with what the files of a container offer (browse, edit, create, rename, delete, copy in and out). The plugin looks into it through a container of its own (`busybox:stable`, pulled if needed): no network, hidden from the lists, removed when the tab is closed or the volume removed, and when the editor quits. If the editor is killed, it ends by itself within an hour, or at the next start of the plugin. It runs as root: new files belong to root. Changing the files of a volume a running service uses (a database) can corrupt its data.

## Registries

Docker Hub, the registries `docker` is logged in to and those you add. **Log in** runs `docker login` (the password only on its standard input; `docker` keeps it as it usually does) and **Log out** `docker logout`: the command line of the machine shares both. A tab per registry lists its repositories (where it allows: Docker Hub and the big forges don't), searches Docker Hub, and shows the tags of a repository, to pull, run or copy. **Push** on an image asks for the registry, the repository and the tag, then tags and pushes.

To list them, the plugin asks the registry's API with what `docker` kept (its configuration or its credential helper): sent only to that registry and to the token server it names, over HTTPS (HTTP for `localhost` only). The certificates of the system are trusted. Identity tokens (some cloud registries) are not used: such a registry is asked without an account.

## Cleanup

Disk usage by kind, then what to remove: stopped containers, dangling or unused images, unused networks, anonymous or all unused volumes, build cache — optionally only what is older than a given age (not for volumes). Each box ticked says what it would remove; the commands are shown and confirmed before anything runs, and the room won back is reported. Only dangling images and unused build cache are ticked at first.

## In Dockerfiles and compose files

`Dockerfile`, `Dockerfile.*`, `*.dockerfile`, `Containerfile`, `compose*.yml` and `docker-compose*.yml`:

- **▶ in the gutter** (Ardoise 2.10+) on `services:`, on each service and on each `FROM`: up, logs, shell… of that service, or build (and run) up to that stage;
- the same buttons at the top of the panel (any version), and the command **Docker: Run This File…**.

A `compose.override.yml` beside a default compose file goes with it.

**Completion** in Dockerfiles (Ardoise 2.10+, as you type and on Ctrl+Space): instructions with what they do, their options and values (`--from=`, `--platform=`, `--mount=`…), after `FROM` the earlier stages, the images of the engine and common official ones, the variables of `ARG` and `ENV` after `$`, and the files of the build context after `COPY` and `ADD`.

### Problems, completion, going to a definition

- **Dockerfile**: a linter (unknown instruction, `FROM` first, unpinned or `latest` base, stages that don't exist, `apt-get` without `-y` / `--no-install-recommends` / list cleanup, `ADD` for `COPY`, `cd` in `RUN`, `sudo`, relative `WORKDIR`, `MAINTAINER`, secrets in `ENV`/`ARG`, a last `USER root`…), with quick fixes where one is safe.
- **Compose**: the file is checked as it stands (undefined networks, volumes, secrets, services, a service that depends on itself, unquoted ports, `version:`, `latest`, unset `${VARIABLES}` compared with the `.env`) and by `docker compose config`, whose error is shown at its line.
- **`devcontainer.json`** that is not JSON is told at its line.
- The problems are published when the file is opened, saved, or becomes the active file (not while typing).
- **Completion** in compose files: top-level keys, the keys of a service, of `build`, `healthcheck`, `deploy`, `develop`, `logging`, values (`restart`, `pull_policy`, conditions…), images of the engine, networks, volumes and secrets already defined, `${VARIABLES}` of the `.env`.
- **Go to a definition** (button *Go to a definition…* or the command): services, networks, volumes, secrets and configs of a compose file, the stages and `ARG`s of a Dockerfile, the targets of a bake file. The editor gives a plugin no cursor position, so it is a list, not a ctrl-click.

### New files

The **New Docker file…** button (or the command) makes a Dockerfile (Node.js, Python, Go, Rust, Java, PHP, static site, plain), a compose file (web + PostgreSQL with an Adminer profile, MySQL, Redis, static site, an app with Compose Watch), a `.dockerignore`, or runs `docker init` in the console. It never overwrites a file.

### Dev containers

With a `.devcontainer/devcontainer.json` (or `.devcontainer.json`) in the first open folder that has one, the panel shows the **Dev Container**: start, rebuild from scratch, shell, stop, remove. Images, Dockerfiles, compose services, mounts, `forwardPorts`, `containerEnv`, `remoteUser`, `runArgs` and the lifecycle commands are done by the plugin. **Features** need the `devcontainer` command (`@devcontainers/cli`); without it they are left out, and the plugin says so.

## The console

Shells, logs, builds, pulls and Compose run in real terminals, one tab each, in a console tab among the files.

## Build

```sh
cargo test       # the tests of tests/drive.rs use the Docker engine of the machine, if any
cargo build --release && mkdir -p bin && cp target/release/docker-plugin bin/
```

Then in Ardoise: **Preferences › Plugins › Link a folder…** and pick this folder.

`tests/drive.rs` only makes things named `ardoise-test-…` (it may pull `busybox:stable` and `registry:2`, a registry of its own on `localhost`), gives the plugin a Docker configuration of its own, and a `docker` that refuses every `prune`.

## License

MIT

## Interface (1.3.0)

- Barre du haut : actualiser, console, et un bouton « + » (nouveau conteneur, image, volume, réseau, fichier Docker, registre, nettoyage).
- Arbre : état `●`/`○`/`‖`, pastille de santé seulement si anormale (malsain, démarrage), CPU · RAM d'un conteneur qui tourne, images regroupées par dépôt, filtre qui masque les groupes vides.
- Fichier ouvert : carte avec Up / Down (menus déroulants), vérification (`docker compose config -q`), services avec ▶, liste des problèmes du lint.
- Menus par intention, pictos, entrées destructives en rouge en fin de groupe, entrées inutilisables grisées.
- Détail : cartes en deux colonnes, secrets masqués (bouton Afficher), cartes de statistiques avec courbes.

Les limites de l'éditeur rencontrées sont notées dans `LIMITES.md`.
