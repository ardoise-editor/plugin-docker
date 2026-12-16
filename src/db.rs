//! Database servers in containers: how to reach one from the editor (a
//! connection URL the Database plugin takes, a `.env` it imports) and from
//! a terminal (the SQL shell of the image).

use serde_json::Value;

use crate::ports::{self, Published};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Postgres,
    Mysql,
}

impl Dialect {
    /// The system an image is, from its name (`postgres:17`,
    /// `bitnami/postgresql`, `mariadb`, `ghcr.io/x/mysql:8`).
    pub fn of_image(image: &str) -> Option<Dialect> {
        let name = image
            .rsplit_once('/')
            .map_or(image, |(_, name)| name)
            .split([':', '@'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if name.contains("postgres") || name.contains("timescale") || name.contains("postgis") {
            Some(Dialect::Postgres)
        } else if name.contains("mysql") || name.contains("mariadb") {
            Some(Dialect::Mysql)
        } else {
            None
        }
    }

    pub fn port(self) -> u16 {
        match self {
            Dialect::Postgres => 5432,
            Dialect::Mysql => 3306,
        }
    }

    fn scheme(self) -> &'static str {
        match self {
            Dialect::Postgres => "postgres",
            Dialect::Mysql => "mysql",
        }
    }
}

/// What a container says of its server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub dialect: Dialect,
    pub user: String,
    pub password: String,
    /// The variable of the container that holds the password.
    pub secret: String,
    pub database: String,
}

/// The value of `KEY=value` among the variables of a container.
fn var<'a>(env: &'a [String], key: &str) -> Option<&'a str> {
    env.iter()
        .find_map(|e| e.strip_prefix(key).and_then(|r| r.strip_prefix('=')))
        .filter(|v| !v.is_empty())
}

/// The user, the password and the database the official images are started
/// with (their defaults where the image has some).
pub fn server(dialect: Dialect, env: &[String]) -> Server {
    match dialect {
        Dialect::Postgres => {
            let user = var(env, "POSTGRES_USER").unwrap_or("postgres");
            Server {
                dialect,
                user: user.into(),
                password: var(env, "POSTGRES_PASSWORD").unwrap_or_default().into(),
                secret: "POSTGRES_PASSWORD".into(),
                database: var(env, "POSTGRES_DB").unwrap_or(user).into(),
            }
        }
        Dialect::Mysql => {
            let first = |keys: &[&str]| keys.iter().find_map(|k| var(env, k));
            let named = first(&["MYSQL_USER", "MARIADB_USER"]);
            let keys: &[&str] = if named.is_some() {
                &["MYSQL_PASSWORD", "MARIADB_PASSWORD"]
            } else {
                &["MYSQL_ROOT_PASSWORD", "MARIADB_ROOT_PASSWORD"]
            };
            let user = named.unwrap_or("root");
            let secret = keys
                .iter()
                .find(|k| var(env, k).is_some())
                .copied()
                .unwrap_or_default();
            let password = var(env, secret).unwrap_or_default();
            Server {
                dialect,
                user: user.into(),
                password: password.into(),
                secret: secret.into(),
                database: first(&["MYSQL_DATABASE", "MARIADB_DATABASE"])
                    .unwrap_or_default()
                    .into(),
            }
        }
    }
}

/// The variables of a container as `docker inspect` lists them.
pub fn env_of(inspect: &Value) -> Vec<String> {
    inspect
        .pointer("/Config/Env")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// A part of a URL, written so that no character in it means something.
fn encode(part: &str) -> String {
    part.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The port of the host a container's port is published on.
pub fn host_port(column: &str, port: u16) -> Option<Published> {
    ports::published(column)
        .into_iter()
        .find(|p| p.port == port && p.web())
}

impl Server {
    /// `postgres://user:password@host:port/database`.
    pub fn url(&self, host: &str, port: u16) -> String {
        let login = if self.password.is_empty() {
            encode(&self.user)
        } else {
            format!("{}:{}", encode(&self.user), encode(&self.password))
        };
        format!(
            "{}://{login}@{host}:{port}/{}",
            self.dialect.scheme(),
            encode(&self.database)
        )
    }

    /// What the Database plugin imports from a `.env` file.
    pub fn env_file(&self, host: &str, port: u16) -> String {
        format!("DATABASE_URL={}\n", self.url(host, port))
    }

    /// The command that opens the SQL shell of the image. The password
    /// never is on a command line: the shell inside the container reads it
    /// from the variable the container was started with.
    pub fn shell(&self, container: &str) -> Vec<String> {
        let (variable, program, mut login) = match self.dialect {
            Dialect::Postgres => (
                "PGPASSWORD",
                "psql",
                vec!["-U".to_string(), self.user.clone(), self.database.clone()],
            ),
            Dialect::Mysql => {
                let mut login = vec!["-u".to_string(), self.user.clone()];
                if !self.database.is_empty() {
                    login.push(self.database.clone());
                }
                ("MYSQL_PWD", "mysql", login)
            }
        };
        let mut args: Vec<String> = ["exec", "-it", container].map(String::from).to_vec();
        if self.secret.is_empty() || self.password.is_empty() {
            args.push(program.into());
        } else {
            args.extend([
                "sh".to_string(),
                "-c".into(),
                format!("{variable}=\"${}\" exec {program} \"$@\"", self.secret),
                "sh".into(),
            ]);
        }
        args.append(&mut login);
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_server_is_known_by_its_image() {
        for (image, dialect) in [
            ("postgres:17", Dialect::Postgres),
            ("docker.io/bitnami/postgresql:16", Dialect::Postgres),
            ("postgis/postgis", Dialect::Postgres),
            ("timescale/timescaledb:latest-pg16", Dialect::Postgres),
            ("mysql:8", Dialect::Mysql),
            ("registry:5000/team/mariadb@sha256:abc", Dialect::Mysql),
        ] {
            assert_eq!(Dialect::of_image(image), Some(dialect), "{image}");
        }
        for image in [
            "nginx",
            "redis:7",
            "myorg/postgres-exporter-less/app",
            "busybox",
        ] {
            // Only the name of the image counts, not its folders.
            assert!(Dialect::of_image(image).is_none(), "{image} is no database");
        }
    }

    #[test]
    fn postgres_defaults_are_those_of_the_image() {
        let s = server(Dialect::Postgres, &env(&["PATH=/x"]));
        assert_eq!(
            (s.user.as_str(), s.database.as_str()),
            ("postgres", "postgres")
        );
        assert_eq!(
            s.url("localhost", 5432),
            "postgres://postgres@localhost:5432/postgres"
        );
        let s = server(
            Dialect::Postgres,
            &env(&[
                "POSTGRES_USER=app",
                "POSTGRES_PASSWORD=p@ss/w:rd",
                "POSTGRES_DB=shop",
            ]),
        );
        assert_eq!(
            s.url("db.example", 15432),
            "postgres://app:p%40ss%2Fw%3Ard@db.example:15432/shop"
        );
    }

    #[test]
    fn mysql_takes_root_unless_a_user_is_made() {
        let s = server(
            Dialect::Mysql,
            &env(&["MYSQL_ROOT_PASSWORD=secret", "MYSQL_DATABASE=shop"]),
        );
        assert_eq!(
            s.url("localhost", 3306),
            "mysql://root:secret@localhost:3306/shop"
        );
        let s = server(
            Dialect::Mysql,
            &env(&[
                "MARIADB_USER=u",
                "MARIADB_PASSWORD=pw",
                "MARIADB_ROOT_PASSWORD=root",
            ]),
        );
        assert_eq!((s.user.as_str(), s.password.as_str()), ("u", "pw"));
    }

    #[test]
    fn the_shell_reads_the_password_in_the_container() {
        let s = server(
            Dialect::Postgres,
            &env(&["POSTGRES_PASSWORD=pw", "POSTGRES_DB=d"]),
        );
        let args = s.shell("box");
        assert_eq!(
            args.join(" "),
            "exec -it box sh -c PGPASSWORD=\"$POSTGRES_PASSWORD\" exec psql \"$@\" sh -U postgres d"
        );
        assert!(!args.iter().any(|a| a.contains("pw")));
        let m = server(Dialect::Mysql, &env(&["MYSQL_ROOT_PASSWORD=pw"]));
        assert!(m
            .shell("box")
            .join(" ")
            .contains("MYSQL_PWD=\"$MYSQL_ROOT_PASSWORD\""));
        assert!(!m.shell("box").iter().any(|a| a.contains("pw")));
        let none = server(Dialect::Postgres, &env(&[]));
        assert_eq!(
            none.shell("box").join(" "),
            "exec -it box psql -U postgres postgres"
        );
    }

    #[test]
    fn the_env_file_is_one_the_database_plugin_reads() {
        let s = server(Dialect::Postgres, &env(&["POSTGRES_PASSWORD=pw"]));
        assert_eq!(
            s.env_file("localhost", 5432),
            "DATABASE_URL=postgres://postgres:pw@localhost:5432/postgres\n"
        );
    }

    #[test]
    fn the_published_port_of_the_server_is_found() {
        let found = host_port("0.0.0.0:55432->5432/tcp, [::]:55432->5432/tcp", 5432).unwrap();
        assert_eq!(found.host_port, 55432);
        assert!(host_port("5432/tcp", 5432).is_none());
        assert!(host_port("0.0.0.0:80->80/tcp", 5432).is_none());
    }
}
