//! Starting points for the files Docker reads: a Dockerfile for the
//! languages most used, a compose file for the stacks most made, and what
//! to leave out of a build.

/// A model: its id (the word of the plugin says what it is), its text.
pub type Template = (&'static str, &'static str);

pub const DOCKERFILES: &[Template] = &[
    ("node", NODE),
    ("python", PYTHON),
    ("go", GO),
    ("rust", RUST),
    ("java", JAVA),
    ("php", PHP),
    ("static", STATIC),
    ("generic", GENERIC),
];

pub const COMPOSES: &[Template] = &[
    ("web_postgres", WEB_POSTGRES),
    ("web_mysql", WEB_MYSQL),
    ("web_redis", WEB_REDIS),
    ("static_site", STATIC_SITE),
    ("dev_watch", DEV_WATCH),
];

pub const IGNORES: &[Template] = &[("ignore", IGNORE)];

const NODE: &str = "\
# syntax=docker/dockerfile:1
FROM node:22-alpine AS deps
WORKDIR /app
COPY package*.json ./
RUN npm ci --omit=dev

FROM node:22-alpine
WORKDIR /app
ENV NODE_ENV=production
COPY --from=deps /app/node_modules ./node_modules
COPY . .
EXPOSE 3000
USER node
CMD [\"node\", \"index.js\"]
";

const PYTHON: &str = "\
# syntax=docker/dockerfile:1
FROM python:3.13-slim
ENV PYTHONDONTWRITEBYTECODE=1 \\
    PYTHONUNBUFFERED=1
WORKDIR /app
COPY requirements.txt ./
RUN pip install --no-cache-dir -r requirements.txt
COPY . .
EXPOSE 8000
USER nobody
CMD [\"python\", \"main.py\"]
";

const GO: &str = "\
# syntax=docker/dockerfile:1
FROM golang:1.24 AS build
WORKDIR /src
COPY go.mod go.sum ./
RUN go mod download
COPY . .
RUN CGO_ENABLED=0 go build -o /out/app .

FROM gcr.io/distroless/static-debian12:nonroot
COPY --from=build /out/app /app
EXPOSE 8080
USER nonroot
ENTRYPOINT [\"/app\"]
";

const RUST: &str = "\
# syntax=docker/dockerfile:1
FROM rust:1.90 AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release

FROM debian:12-slim
RUN apt-get update \\
 && apt-get install -y --no-install-recommends ca-certificates \\
 && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/app /usr/local/bin/app
USER nobody
CMD [\"app\"]
";

const JAVA: &str = "\
# syntax=docker/dockerfile:1
FROM maven:3.9-eclipse-temurin-21 AS build
WORKDIR /src
COPY pom.xml ./
RUN mvn -B dependency:go-offline
COPY src ./src
RUN mvn -B package -DskipTests

FROM eclipse-temurin:21-jre
WORKDIR /app
COPY --from=build /src/target/*.jar app.jar
EXPOSE 8080
USER 1000
ENTRYPOINT [\"java\", \"-jar\", \"app.jar\"]
";

const PHP: &str = "\
# syntax=docker/dockerfile:1
FROM php:8.4-apache
RUN docker-php-ext-install pdo pdo_mysql
COPY . /var/www/html/
EXPOSE 80
";

const STATIC: &str = "\
# syntax=docker/dockerfile:1
FROM nginx:1.27-alpine
COPY . /usr/share/nginx/html
EXPOSE 80
";

const GENERIC: &str = "\
# syntax=docker/dockerfile:1
FROM debian:12-slim
WORKDIR /app
COPY . .
CMD [\"bash\"]
";

const WEB_POSTGRES: &str = "\
services:
  web:
    build: .
    ports:
      - \"8000:8000\"
    environment:
      DATABASE_URL: postgres://app:${DB_PASSWORD:-app}@db:5432/app
    depends_on:
      db:
        condition: service_healthy
  db:
    image: postgres:17
    environment:
      POSTGRES_USER: app
      POSTGRES_PASSWORD: ${DB_PASSWORD:-app}
      POSTGRES_DB: app
    volumes:
      - db-data:/var/lib/postgresql/data
    healthcheck:
      test: [\"CMD-SHELL\", \"pg_isready -U app -d app\"]
      interval: 5s
      timeout: 3s
      retries: 10
  adminer:
    image: adminer:4
    profiles: [tools]
    ports:
      - \"8080:8080\"
    depends_on:
      - db
volumes:
  db-data:
";

const WEB_MYSQL: &str = "\
services:
  web:
    build: .
    ports:
      - \"8000:8000\"
    environment:
      DATABASE_URL: mysql://app:${DB_PASSWORD:-app}@db:3306/app
    depends_on:
      db:
        condition: service_healthy
  db:
    image: mysql:8.4
    environment:
      MYSQL_ROOT_PASSWORD: ${DB_ROOT_PASSWORD:-root}
      MYSQL_USER: app
      MYSQL_PASSWORD: ${DB_PASSWORD:-app}
      MYSQL_DATABASE: app
    volumes:
      - db-data:/var/lib/mysql
    healthcheck:
      test: [\"CMD\", \"mysqladmin\", \"ping\", \"-h\", \"localhost\"]
      interval: 5s
      timeout: 3s
      retries: 20
volumes:
  db-data:
";

const WEB_REDIS: &str = "\
services:
  web:
    build: .
    ports:
      - \"8000:8000\"
    environment:
      REDIS_URL: redis://cache:6379
    depends_on:
      cache:
        condition: service_healthy
  cache:
    image: redis:7-alpine
    volumes:
      - cache-data:/data
    healthcheck:
      test: [\"CMD\", \"redis-cli\", \"ping\"]
      interval: 5s
      timeout: 3s
      retries: 10
volumes:
  cache-data:
";

const STATIC_SITE: &str = "\
services:
  site:
    image: nginx:1.27-alpine
    ports:
      - \"8080:80\"
    volumes:
      - ./public:/usr/share/nginx/html:ro
    restart: unless-stopped
";

const DEV_WATCH: &str = "\
services:
  app:
    build: .
    ports:
      - \"3000:3000\"
    develop:
      watch:
        - action: sync
          path: ./src
          target: /app/src
        - action: rebuild
          path: ./package.json
";

const IGNORE: &str = "\
.git
.gitignore
.env
.env.*
*.log
node_modules
target
dist
build
__pycache__
.venv
.idea
.vscode
Dockerfile*
compose*.y*ml
docker-compose*.y*ml
.dockerignore
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_model_has_its_own_id() {
        let mut ids: Vec<&str> = DOCKERFILES
            .iter()
            .chain(COMPOSES)
            .chain(IGNORES)
            .map(|(id, _)| *id)
            .collect();
        let count = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), count);
    }

    #[test]
    fn the_dockerfiles_have_no_mistake_of_those_the_plugin_knows() {
        for (id, text) in DOCKERFILES {
            let found = crate::dockerlint::lint(text);
            assert!(
                found.is_empty(),
                "{id}: {:?}",
                found.iter().map(|d| (&d.code, d.line)).collect::<Vec<_>>()
            );
            assert!(text.starts_with("# syntax=docker/dockerfile:1\n"), "{id}");
            assert!(text.contains("\nFROM "), "{id}");
        }
    }

    #[test]
    fn the_compose_files_have_no_mistake_of_those_the_plugin_knows() {
        for (id, text) in COMPOSES {
            let found = crate::composefile::lint(text, std::path::Path::new("/nowhere"));
            assert!(
                found.is_empty(),
                "{id}: {:?}",
                found.iter().map(|d| (&d.code, d.line)).collect::<Vec<_>>()
            );
            assert!(text.starts_with("services:\n"), "{id}");
        }
    }

    /// Compose itself accepts the models (when an engine is there to ask).
    #[test]
    fn compose_accepts_the_compose_models() {
        let there = std::process::Command::new("docker")
            .args(["compose", "version"])
            .output()
            .is_ok_and(|o| o.status.success());
        if !there {
            return;
        }
        for (id, text) in COMPOSES {
            let dir =
                std::env::temp_dir().join(format!("ardoise-model-{}-{id}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("compose.yaml"), text).unwrap();
            let out = std::process::Command::new("docker")
                .args(["compose", "config", "-q"])
                .current_dir(&dir)
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&dir);
            assert!(
                out.status.success(),
                "{id}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}
