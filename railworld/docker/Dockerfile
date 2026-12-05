# The world generator service with Java 21 for its Minecraft servers. The binaries come prebuilt from the workflow
# (dist/<arch>/railworld and railgen); the mods are sent by the app and kept in the volume with the jobs.
FROM eclipse-temurin:21-jre-noble
ARG TARGETARCH
COPY dist/${TARGETARCH}/railworld dist/${TARGETARCH}/railgen /usr/local/bin/
COPY entrypoint.sh /usr/local/bin/railworld-entrypoint
RUN chmod +x /usr/local/bin/railworld /usr/local/bin/railgen /usr/local/bin/railworld-entrypoint
ENV RAILWORLD_PARALLEL=1
VOLUME /data
EXPOSE 7878
ENTRYPOINT ["/usr/local/bin/railworld-entrypoint"]
