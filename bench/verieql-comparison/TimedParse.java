// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

// TimedParse: runs QED's own parser (org.qed.Main.parseFile) on each .sql path read from stdin,
// one per line, in one JVM, and prints one JSON line per path:
//   {"path": ..., "ok": <the parser wrote path's .json>, "seconds": ..., "error": <its stderr>}
// The parser itself is unchanged; this only times it and captures what it prints.
// qed_original.py gives each JVM one path: the parser's answer for a file depends on the files the
// same JVM parsed before it (see parse_one there).
// Usage: java --enable-preview -cp qed-parser-...-jar-with-dependencies.jar:driver TimedParse LIMIT_SECONDS

import com.fasterxml.jackson.databind.ObjectMapper;
import com.fasterxml.jackson.databind.node.ObjectNode;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.concurrent.*;

public class TimedParse {
    public static void main(String[] args) throws Exception {
        double limit = Double.parseDouble(args[0]);
        ObjectMapper mapper = new ObjectMapper();
        PrintStream out = new PrintStream(new FileOutputStream(FileDescriptor.out), true, StandardCharsets.UTF_8);
        BufferedReader in = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
        ThreadFactory daemons = r -> { Thread t = new Thread(r); t.setDaemon(true); return t; };
        String line;
        while ((line = in.readLine()) != null) {
            String path = line.trim();
            if (path.isEmpty()) continue;
            Path json = Paths.get(path.replaceAll("\\.sql$", ".json"));
            Files.deleteIfExists(json);
            ByteArrayOutputStream buf = new ByteArrayOutputStream();
            PrintStream capture = new PrintStream(buf, true, StandardCharsets.UTF_8);
            System.setErr(capture);
            System.setOut(capture);
            ExecutorService ex = Executors.newSingleThreadExecutor(daemons);
            long t0 = System.nanoTime();
            String status = null;
            Future<?> f = ex.submit(() -> org.qed.Main.parseFile(path));
            try {
                f.get((long) (limit * 1000), TimeUnit.MILLISECONDS);
            } catch (TimeoutException e) {
                f.cancel(true);
                status = "parse timed out after " + limit + " s";
            } catch (ExecutionException e) {
                status = "parser threw " + e.getCause();
            }
            double secs = (System.nanoTime() - t0) / 1e9;
            ex.shutdownNow();
            String err = buf.toString(StandardCharsets.UTF_8)
                    .replaceAll("(?m)^SLF4J:.*\\R?", "").trim();
            if (status != null) err = (status + "\n" + err).trim();
            ObjectNode o = mapper.createObjectNode();
            o.put("path", path);
            o.put("ok", status == null && Files.exists(json));
            o.put("seconds", secs);
            o.put("error", err);
            out.println(mapper.writeValueAsString(o));
        }
    }
}
