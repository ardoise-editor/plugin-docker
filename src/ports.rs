//! The ports a container publishes (as `docker ps` says them), and the
//! addresses to open them at.

/// A port of the container published on the engine's host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    /// The address it listens on (`0.0.0.0`, `::`, `127.0.0.1`).
    pub ip: String,
    pub host_port: u16,
    pub port: u16,
    pub proto: String,
}

impl Published {
    /// Whether a browser can talk to it.
    pub fn web(&self) -> bool {
        self.proto == "tcp"
    }

    /// `https` for the ports that are usually secure, else `http`.
    pub fn scheme(&self) -> &'static str {
        if matches!(self.port, 443 | 8443) {
            "https"
        } else {
            "http"
        }
    }

    /// Where to open it, `host` being where the engine runs.
    pub fn url(&self, host: &str) -> String {
        format!("{}://{host}:{}", self.scheme(), self.host_port)
    }
}

/// At most this many ports of a range are listed.
const RANGE: u16 = 64;

fn numbers(range: &str) -> Vec<u16> {
    match range.split_once('-') {
        Some((a, b)) => match (a.parse::<u16>(), b.parse::<u16>()) {
            (Ok(a), Ok(b)) if a <= b => (a..=b).take(RANGE as usize).collect(),
            _ => Vec::new(),
        },
        None => range.parse().into_iter().collect(),
    }
}

/// The published ports of the `Ports` column: `0.0.0.0:8080->80/tcp,
/// [::]:8080->80/tcp, 5432/tcp`. A port bound on both families is one.
pub fn published(column: &str) -> Vec<Published> {
    let mut found: Vec<Published> = Vec::new();
    for part in column.split(',') {
        let Some((outside, inside)) = part.trim().split_once("->") else {
            continue;
        };
        let (inside, proto) = inside.split_once('/').unwrap_or((inside, "tcp"));
        // The address is what comes before the last colon.
        let (ip, host_ports) = match outside.rsplit_once(':') {
            Some((ip, ports)) => (ip.trim_matches(['[', ']']), ports),
            None => ("", outside),
        };
        for (host_port, port) in numbers(host_ports).into_iter().zip(numbers(inside)) {
            let one = Published {
                ip: ip.to_string(),
                host_port,
                port,
                proto: proto.to_string(),
            };
            if !found
                .iter()
                .any(|p| p.host_port == one.host_port && p.proto == one.proto)
            {
                found.push(one);
            }
        }
    }
    found
}

/// Where the engine of a Docker endpoint runs, as a browser would say it:
/// `localhost` for a socket, the host of a `tcp://` or `ssh://` endpoint.
pub fn access_host(endpoint: &str) -> String {
    let Some((scheme, rest)) = endpoint.split_once("://") else {
        return "localhost".into();
    };
    if !matches!(scheme, "tcp" | "ssh" | "http" | "https") {
        return "localhost".into();
    }
    let rest = rest.split('/').next().unwrap_or(rest);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
    // The port of the endpoint is the daemon's, not the container's.
    let host = if let Some(inner) = rest.strip_prefix('[') {
        inner.split(']').next().map(|h| format!("[{h}]"))
    } else {
        rest.rsplit_once(':')
            .map(|(h, _)| h.to_string())
            .or_else(|| Some(rest.to_string()))
    };
    host.filter(|h| !h.is_empty())
        .unwrap_or_else(|| "localhost".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_published_ports_are_read_once_each() {
        let found =
            published("0.0.0.0:8080->80/tcp, [::]:8080->80/tcp, 5432/tcp, 127.0.0.1:5353->53/udp");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].host_port, 8080);
        assert_eq!(found[0].port, 80);
        assert!(found[0].web());
        assert_eq!(found[1].proto, "udp");
        assert!(!found[1].web());
        assert_eq!(found[1].ip, "127.0.0.1");
    }

    #[test]
    fn a_range_is_a_port_each() {
        let found = published("0.0.0.0:3000-3002->4000-4002/tcp");
        let pairs: Vec<(u16, u16)> = found.iter().map(|p| (p.host_port, p.port)).collect();
        assert_eq!(pairs, [(3000, 4000), (3001, 4001), (3002, 4002)]);
        assert!(published("0.0.0.0:9-1->80/tcp").is_empty());
        assert!(published("").is_empty());
    }

    #[test]
    fn a_secure_port_opens_in_https() {
        let found = published("0.0.0.0:8443->443/tcp, 0.0.0.0:80->80/tcp");
        assert_eq!(found[0].url("localhost"), "https://localhost:8443");
        assert_eq!(found[1].url("box.example"), "http://box.example:80");
    }

    #[test]
    fn the_host_of_an_endpoint_is_where_its_ports_are() {
        assert_eq!(access_host("unix:///var/run/docker.sock"), "localhost");
        assert_eq!(access_host(""), "localhost");
        assert_eq!(access_host("tcp://10.0.0.5:2375"), "10.0.0.5");
        assert_eq!(access_host("ssh://me@server.example"), "server.example");
        assert_eq!(
            access_host("ssh://me@server.example:2222"),
            "server.example"
        );
        assert_eq!(access_host("tcp://[fe80::1]:2376"), "[fe80::1]");
        assert_eq!(access_host("npipe:////./pipe/docker_engine"), "localhost");
    }
}
