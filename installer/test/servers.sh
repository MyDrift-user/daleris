#!/bin/bash
# Real servers for the tests in src/remote/tests.rs: OpenSSH, vsftpd (explicit, implicit and no TLS), ProFTPD and
# Apache's WebDAV, all in one container on a docker network of its own.
#
#   installer/test/servers.sh start     starts them and writes what the tests need to know to the file given with ENV
#   installer/test/servers.sh start cloud   the same with a Nextcloud, which is a big download and takes a minute
#   installer/test/servers.sh stop      removes the container and the network
#
# Then, in a container with Rust on the network daleris-test:
#   cargo test live_ -- --ignored --nocapture --test-threads 1
# with the variables from that file. The user, the password and the keys are made for this and are used nowhere else.
set -eu
NAME=daleris-test-servers NET=daleris-test CLOUD=daleris-test-cloud
ENV=${ENV:-/tmp/daleris-test-servers.env}

stop() {
  docker rm -f -v "$NAME" "$CLOUD" >/dev/null 2>&1 || true
  docker network rm "$NET" >/dev/null 2>&1 || true
}

case ${1:-} in
stop) stop; exit 0 ;;
start) stop ;;
*) echo "servers.sh start or stop"; exit 2 ;;
esac

docker network create "$NET" >/dev/null
names=()
for n in sftp ftp ftps plain pro dav; do names+=(--network-alias "$n" --network-alias "$n-alias" --network-alias "$n-other"); done
docker run -d --name "$NAME" --network "$NET" "${names[@]}" debian:trixie-slim sleep infinity >/dev/null

docker exec -i "$NAME" bash -eu <<'SETUP'
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq >/dev/null
apt-get install -y -qq openssh-server vsftpd apache2 apache2-utils openssl libhiredis1.1.0 libpcre2-posix3 libmemcached11t64 libmemcachedutil2t64 libsodium23 libacl1 >/dev/null 2>&1
# Debian lets only one FTP server be installed, so the second is just unpacked
(cd /tmp; apt-get download -qq proftpd-core proftpd-mod-crypto 2>/dev/null; for d in proftpd-*.deb; do dpkg-deb -x "$d" /; done)
useradd -m -s /bin/bash me
echo 'me:daleris test' | chpasswd
fill() { mkdir -p "$1/long"; (cd "$1/long"; for i in $(seq 5000); do : >"Datei $i äöü.txt"; done); }
fill /home/me/up
# a key with a password, for the user
ssh-keygen -q -t ed25519 -N 'open sesame' -f /root/key
mkdir -p /home/me/.ssh; cp /root/key.pub /home/me/.ssh/authorized_keys; chown -R me:me /home/me; chmod 700 /home/me/.ssh
openssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj /CN=localhost -keyout /root/tls.key -out /root/tls.crt 2>/dev/null
mkdir -p /run/sshd /var/run/vsftpd/empty; /usr/sbin/sshd

common='listen=YES
listen_ipv6=NO
background=YES
local_enable=YES
write_enable=YES
anonymous_enable=NO
pam_service_name=vsftpd
seccomp_sandbox=NO
data_connection_timeout=5
local_umask=022'
tls='ssl_enable=YES
rsa_cert_file=/root/tls.crt
rsa_private_key_file=/root/tls.key
force_local_logins_ssl=YES
force_local_data_ssl=YES
require_ssl_reuse=YES
ssl_ciphers=HIGH'
echo /bin/bash >>/etc/shells
printf '%s\n%s\nlisten_port=21\n' "$common" "$tls" >/etc/vsftpd-explicit.conf
printf '%s\n%s\nlisten_port=990\nimplicit_ssl=YES\n' "$common" "$tls" >/etc/vsftpd-implicit.conf
printf '%s\nlisten_port=2121\n' "$common" >/etc/vsftpd-plain.conf
# one that lets nobody make folders, and one that lets a user in once
printf '%s\nlisten_port=2122\ncmds_denied=MKD\n' "$common" >/etc/vsftpd-nomkd.conf
printf '%s\nlisten_port=2123\nmax_per_ip=1\n' "$common" >/etc/vsftpd-once.conf
for c in explicit implicit plain nomkd once; do vsftpd /etc/vsftpd-$c.conf; done

cat >/etc/proftpd/proftpd.conf <<'CONF'
ModulePath /usr/lib/proftpd
LoadModule mod_xfer.c
LoadModule mod_ls.c
LoadModule mod_tls.c
ServerName test
Port 2100
User nobody
Group nogroup
UseIPv6 off
RequireValidShell off
PersistentPasswd off
TimeoutStalled 5
<IfModule mod_tls.c>
TLSEngine on
TLSRequired on
TLSRSACertificateFile /root/tls.crt
TLSRSACertificateKeyFile /root/tls.key
</IfModule>
CONF
proftpd
# another that lets a user in once, and says to the second one what it says to a wrong password
cat >/etc/proftpd/once.conf <<'CONF'
ModulePath /usr/lib/proftpd
LoadModule mod_xfer.c
LoadModule mod_ls.c
ServerName once
Port 2101
User nobody
Group nogroup
UseIPv6 off
RequireValidShell off
PersistentPasswd off
PidFile /run/proftpd-once.pid
ScoreboardFile /run/proftpd-once.scoreboard
MaxClientsPerUser 1 "Login incorrect."
CONF
proftpd -c /etc/proftpd/once.conf

# files of somebody else in a folder of ours, and a log that never stands still
mkdir -p /home/me/theirs /home/me/busy; chown me:me /home/me/theirs /home/me/busy
for m in 600 644 666 664; do echo old >/home/me/theirs/$m; chown www-data:www-data /home/me/theirs/$m; chmod $m /home/me/theirs/$m; done
echo old >/home/me/theirs/group; chown me:www-data /home/me/theirs/group; chmod 660 /home/me/theirs/group
setsid sh -c 'while sleep 0.005; do echo "a line of a log that is written to all the time" >>/home/me/busy/log; done' >/dev/null 2>&1 &

mkdir -p /srv/dav; fill /srv/dav/up; chown -R www-data /srv/dav
htpasswd -bc /etc/apache2/dav.users me 'daleris test' 2>/dev/null
cat >/etc/apache2/sites-available/dav.conf <<'CONF'
DavLockDB /var/lock/apache2/dav
<VirtualHost *:443>
  SSLEngine on
  SSLCertificateFile /root/tls.crt
  SSLCertificateKeyFile /root/tls.key
  DocumentRoot /srv/dav
  LimitRequestBody 0
  <Directory /srv/dav>
    Dav On
    AuthType Basic
    AuthName test
    AuthUserFile /etc/apache2/dav.users
    Require valid-user
  </Directory>
</VirtualHost>
CONF
a2enmod -q dav dav_fs ssl auth_basic >/dev/null; a2ensite -q dav >/dev/null
apachectl start 2>/dev/null
SETUP

docker cp -q "$NAME:/root/key" "$(dirname "$ENV")/daleris-test-key"
cat >"$ENV" <<VARS
DALERIS_TEST_SERVERS=sftp://me@sftp/home/me/up davs://me@dav/up ftpes://me@ftp/home/me/up ftps://me@ftps/home/me/up ftpes://me@pro:2100/home/me/up ftp://me@plain:2121/home/me/up
DALERIS_TEST_WORD=daleris test
VARS
if [ "${2:-}" = cloud ]; then
  docker run -d --name "$CLOUD" --network "$NET" --network-alias cloud -e SQLITE_DATABASE=nextcloud -e NEXTCLOUD_ADMIN_USER=me -e NEXTCLOUD_ADMIN_PASSWORD='daleris test' -e NEXTCLOUD_TRUSTED_DOMAINS=cloud nextcloud:apache >/dev/null
  for _ in $(seq 150); do
    docker exec "$CLOUD" curl -s http://localhost/status.php 2>/dev/null | grep -q '"installed":true' && break
    sleep 1
  done
  echo "DALERIS_TEST_CLOUD=dav://me@cloud/remote.php/dav/files/me" >>"$ENV"
fi
echo "the servers are up, the variables are in $ENV and the key in $(dirname "$ENV")/daleris-test-key"
