// Differential conformance harness: uftp against LF Energy's shapeshifter-core.
//
// Reads every signed document uftp wrote to <work>/uftp/, and with shapeshifter-core:
//   1. verifies the CS1 signature with the sender role's public key,
//   2. parses the payload (XSD-validated by Shapeshifter's own schemas),
//   3. re-serialises it and signs it with the sender role's secret key,
//   4. writes the result to <work>/shapeshifter/<name>, for uftp to open.
// It also flips one Body byte of each document and expects verification to fail.
// One verdict per document goes to <work>/verdicts.tsv: name, ok|fail, stage, message.
//
// Rules pass: every validator of shapeshifter-core's validation.base and
// validation.message packages, built by reflection with stub supports, judges each case
// under <work>/rules/<case>/ (message.xml signed, refs/*.xml payloads it references).
// Verdicts go to <work>/rule-verdicts.tsv (case, ok|reason), the validator inventory to
// <work>/validators.tsv (class, run|excluded: reason).

import java.lang.reflect.Constructor;
import java.lang.reflect.Proxy;
import java.nio.charset.StandardCharsets;
import java.time.Duration;
import java.util.Base64;
import java.util.Map;
import java.util.Optional;
import java.util.TimeZone;
import java.util.jar.JarFile;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Properties;
import java.util.stream.Stream;

import org.lfenergy.shapeshifter.api.PayloadMessageType;
import org.lfenergy.shapeshifter.api.SignedMessage;
import org.lfenergy.shapeshifter.core.model.UftpMessage;
import org.lfenergy.shapeshifter.core.model.UftpMessageReference;
import org.lfenergy.shapeshifter.core.service.validation.UftpValidationService;
import org.lfenergy.shapeshifter.core.service.validation.UftpValidator;
import org.lfenergy.shapeshifter.core.common.xml.XmlSerializer;
import org.lfenergy.shapeshifter.core.common.xsd.XsdFactory;
import org.lfenergy.shapeshifter.core.common.xsd.XsdSchemaFactoryPool;
import org.lfenergy.shapeshifter.core.common.xsd.XsdSchemaProvider;
import org.lfenergy.shapeshifter.core.common.xsd.XsdValidator;
import org.lfenergy.shapeshifter.core.model.UftpParticipant;
import org.lfenergy.shapeshifter.core.service.crypto.LazySodiumBase64Pool;
import org.lfenergy.shapeshifter.core.service.crypto.LazySodiumFactory;
import org.lfenergy.shapeshifter.core.service.crypto.UftpCryptoService;
import org.lfenergy.shapeshifter.core.service.serialization.UftpSerializer;

public final class Interop {
  public static void main(String[] args) throws Exception {
    Path work = Path.of(args.length > 0 ? args[0] : "work");
    Properties keys = new Properties();
    try (var in = Files.newInputStream(work.resolve("keys.properties"))) {
      keys.load(in);
    }
    var serializer = new UftpSerializer(new XmlSerializer(),
        new XsdValidator(new XsdSchemaProvider(new XsdFactory(new XsdSchemaFactoryPool()))));
    var crypto = new UftpCryptoService(null, new LazySodiumFactory(), new LazySodiumBase64Pool());
    Path out = Files.createDirectories(work.resolve("shapeshifter"));

    List<String> verdicts = new ArrayList<>();
    List<Path> inputs;
    try (Stream<Path> s = Files.list(work.resolve("uftp"))) {
      inputs = s.filter(p -> p.toString().endsWith(".xml")).sorted().toList();
    }
    for (Path file : inputs) {
      String name = file.getFileName().toString();
      String document = Files.readString(file, StandardCharsets.UTF_8);
      String stage = "parse wrapper";
      try {
        SignedMessage signed = serializer.fromSignedXml(document);
        String role = signed.getSenderRole().value();
        stage = "verify";
        String payload = crypto.verifySignedMessage(signed, keys.getProperty(role + ".public"));
        stage = "parse payload";
        var message = serializer.fromPayloadXml(payload);
        stage = "write payload";
        String again = serializer.toXml(message);
        stage = "sign";
        SignedMessage resigned = crypto.signMessage(again,
            new UftpParticipant(signed.getSenderDomain(), signed.getSenderRole()),
            keys.getProperty(role + ".secret"));
        Files.writeString(out.resolve(name), serializer.toXml(resigned), StandardCharsets.UTF_8);
        verdicts.add(name + "\tok\tdone\t");

        // Negative control: one flipped Body byte must not verify.
        byte[] body = signed.getBody().clone();
        body[body.length - 1] ^= 1;
        signed.setBody(body);
        try {
          crypto.verifySignedMessage(signed, keys.getProperty(role + ".public"));
          verdicts.add(name + ".tampered\tok\tverify\taccepted a tampered body");
        } catch (RuntimeException expected) {
          verdicts.add(name + ".tampered\tfail\tverify\t" + oneLine(expected));
        }
      } catch (RuntimeException e) {
        verdicts.add(name + "\tfail\t" + stage + "\t" + oneLine(e));
      }
    }
    Files.write(work.resolve("verdicts.tsv"), verdicts, StandardCharsets.UTF_8);
    verdicts.forEach(System.out::println);
    if (Files.isDirectory(work.resolve("rules"))) {
      rules(work, serializer, crypto, keys);
    }
  }

  /** They read the system clock and cannot judge fixed-date fixtures (SH-05). */
  private static final Map<String, String> EXCLUDED = Map.of(
      "PeriodFutureOrTodayValidator", "reads ZonedDateTime.now(); no clock can be injected",
      "ExpirationInTheFutureValidator", "reads OffsetDateTime.now(); no clock can be injected",
      "NotExpiredValidator", "reads OffsetDateTime.now(); no clock can be injected");

  private static void rules(Path work, UftpSerializer serializer, UftpCryptoService crypto, Properties keys)
      throws Exception {
    // The reference store: the payloads of the 26 fixtures, then each case's own refs.
    List<PayloadMessageType> fixtures = new ArrayList<>();
    try (Stream<Path> s = Files.list(work.resolve("uftp"))) {
      for (Path f : s.filter(p -> p.toString().endsWith(".xml")).sorted().toList()) {
        try {
          fixtures.add(serializer.fromPayloadXml(payloadOf(Files.readString(f, StandardCharsets.UTF_8))));
        } catch (RuntimeException refused) {
          // Metering: the library's own XSD refuses it (SS-21); nothing references it.
        }
      }
    }
    List<String> inventory = new ArrayList<>();
    List<String> verdicts = new ArrayList<>();
    List<Path> cases;
    try (Stream<Path> s = Files.list(work.resolve("rules"))) {
      cases = s.filter(Files::isDirectory).sorted().toList();
    }
    for (Path dir : cases) {
      String name = dir.getFileName().toString();
      List<PayloadMessageType> store = new ArrayList<>();
      Path refs = dir.resolve("refs");
      if (Files.isDirectory(refs)) {
        try (Stream<Path> s = Files.list(refs)) {
          for (Path f : s.sorted().toList()) {
            store.add(serializer.fromPayloadXml(Files.readString(f, StandardCharsets.UTF_8)));
          }
        }
      }
      store.addAll(fixtures);
      inventory.clear();
      var service = new UftpValidationService(validators(store, inventory));
      String verdict;
      try {
        String document = Files.readString(dir.resolve("message.xml"), StandardCharsets.UTF_8);
        SignedMessage signed = serializer.fromSignedXml(document);
        String payloadXml = crypto.verifySignedMessage(signed, keys.getProperty(signed.getSenderRole().value() + ".public"));
        PayloadMessageType payload = serializer.fromPayloadXml(payloadXml);
        var message = UftpMessage.createIncoming(new UftpParticipant(signed), payload, document, payloadXml);
        var result = service.validate(message);
        verdict = result.valid() ? "ok" : "reject: " + result.rejectionReason();
      } catch (RuntimeException e) {
        verdict = "error: " + oneLine(e);
      }
      verdicts.add(name + "\t" + verdict);
    }
    Files.write(work.resolve("rule-verdicts.tsv"), verdicts, StandardCharsets.UTF_8);
    Files.write(work.resolve("validators.tsv"), inventory, StandardCharsets.UTF_8);
    verdicts.forEach(System.out::println);
  }

  /** Every validator class in shapeshifter-core's base and message packages. */
  @SuppressWarnings("unchecked")
  private static List<UftpValidator<? extends PayloadMessageType>> validators(
      List<PayloadMessageType> store, List<String> inventory) throws Exception {
    var location = UftpValidationService.class.getProtectionDomain().getCodeSource().getLocation();
    List<String> names = new ArrayList<>();
    try (var jar = new JarFile(Path.of(location.toURI()).toFile())) {
      jar.stream()
         .map(e -> e.getName())
         .filter(n -> n.matches("org/lfenergy/shapeshifter/core/service/validation/(base|message)/[A-Za-z]+Validator\\.class"))
         .map(n -> n.replace('/', '.').replace(".class", ""))
         .sorted()
         .forEach(names::add);
    }
    List<UftpValidator<? extends PayloadMessageType>> out = new ArrayList<>();
    for (String className : names) {
      Class<?> c = Class.forName(className);
      String simple = c.getSimpleName();
      if (EXCLUDED.containsKey(simple)) {
        inventory.add(simple + "\texcluded: " + EXCLUDED.get(simple));
        continue;
      }
      Constructor<?> ctor = c.getConstructors()[0];
      Object[] args = new Object[ctor.getParameterCount()];
      for (int i = 0; i < args.length; i++) {
        args[i] = stub(ctor.getParameterTypes()[i], store);
      }
      out.add((UftpValidator<? extends PayloadMessageType>) ctor.newInstance(args));
      inventory.add(simple + "\trun");
    }
    return out;
  }

  /**
   * One stub for every support interface. Integrator state is neutral: every participant,
   * contract, congestion point and baseline is known; nothing is a duplicate or revoked.
   * The market is PT15M in Europe/Amsterdam. References are found in the store.
   */
  private static Object stub(Class<?> type, List<PayloadMessageType> store) throws Exception {
    if (!type.isInterface()) {
      // A concrete helper (DuplicateMessageDetection): build it from stubs as well.
      Constructor<?> ctor = type.getConstructors()[0];
      Object[] args = new Object[ctor.getParameterCount()];
      for (int i = 0; i < args.length; i++) {
        args[i] = stub(ctor.getParameterTypes()[i], store);
      }
      return ctor.newInstance(args);
    }
    return Proxy.newProxyInstance(type.getClassLoader(), new Class<?>[] {type}, (proxy, method, args) ->
        switch (method.getName()) {
          case "findDuplicateMessage", "findFlexRevocation" -> Optional.empty();
          case "findReferencedMessage" -> {
            var ref = (UftpMessageReference<?>) args[0];
            yield store.stream()
                       .filter(m -> ref.type().isInstance(m) && ref.messageID().equals(m.getMessageID()))
                       .findFirst();
          }
          case "isSupportedIspDuration" -> Duration.ofMinutes(15).equals(args[0]);
          case "isSupportedTimeZone" -> "Europe/Amsterdam".equals(((TimeZone) args[0]).getID());
          case "toString" -> "stub " + type.getSimpleName();
          case "hashCode" -> System.identityHashCode(proxy);
          case "equals" -> proxy == args[0];
          default -> Boolean.TRUE;
        });
  }

  /** The inner XML of a SignedMessage document: Body without its 64-byte signature. */
  private static String payloadOf(String signedXml) {
    var m = java.util.regex.Pattern.compile("Body=\"([^\"]*)\"").matcher(signedXml);
    if (!m.find()) {
      throw new IllegalStateException("no Body");
    }
    byte[] body = Base64.getMimeDecoder().decode(m.group(1));
    return new String(body, 64, body.length - 64, StandardCharsets.UTF_8);
  }

  private static String oneLine(Throwable e) {
    StringBuilder text = new StringBuilder();
    for (Throwable t = e; t != null; t = t.getCause()) {
      if (!text.isEmpty()) {
        text.append(" <- ");
      }
      text.append(t.getClass().getSimpleName()).append(": ").append(t.getMessage());
    }
    return text.toString().replaceAll("[\\t\\r\\n]+", " ");
  }
}
