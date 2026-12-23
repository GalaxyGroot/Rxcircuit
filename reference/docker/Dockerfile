# Reference build of the C XCircuit (P0): builds ../../src with the repo's own Linux build
# script (Cairo variant: batch mode needs Cairo for text metrics), then runs every corpus
# file through gen_reference.tcl with no display.
#
# Build context = the xcircuit-main repository root:
#   docker build -f Rxcircuit/reference/docker/Dockerfile -t xcircuit-ref .
#   docker run --rm -v "$PWD/Rxcircuit/reference/expected:/out" xcircuit-ref
# Or just: Rxcircuit/reference/build_reference.sh
FROM ubuntu:24.04

ENV DEBIAN_FRONTEND=noninteractive LC_ALL=C.UTF-8 TZ=UTC
RUN apt-get update && apt-get install -y --no-install-recommends \
        build-essential pkg-config tcl8.6 tcl8.6-dev tk8.6-dev libx11-dev libxt-dev libxpm-dev \
        zlib1g-dev libcairo2-dev libfontconfig1-dev fonts-dejavu-core python3 ca-certificates \
        ghostscript fonts-urw-base35 librsvg2-bin \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /xc
COPY src ./src
COPY build_win32 ./build_win32
COPY scripts ./scripts
COPY platform ./platform
RUN bash scripts/build_linux.sh ref cairo \
    && mv _work/pkg/xcircuit-ref-linux-cairo /opt/xcircuit \
    && cp _work/linux/src/xcircdnull /opt/xcircuit/ \
    && cp src/VERSION /opt/xcircuit/C_VERSION \
    && rm -rf _work dist

COPY Rxcircuit/reference /ref
RUN chmod +x /ref/tools/*.sh
VOLUME /out
# Corpus outputs, Tcl API probes (P0-6), reference images (P0-7): tools/docker_run.sh
CMD ["/ref/tools/docker_run.sh"]
