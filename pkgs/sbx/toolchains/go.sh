# The latest Go release, in /usr/local/go.
set -e
version=$(curl -fsSL 'https://go.dev/VERSION?m=text' | head -1)
curl -fsSL "https://go.dev/dl/$version.linux-amd64.tar.gz" | tar -C /usr/local -xz
echo 'export PATH=/usr/local/go/bin:$HOME/go/bin:$PATH' >>~/.profile
