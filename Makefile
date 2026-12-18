# Everything builds in Docker; the host needs only Docker (with BuildKit/buildx).
# Outputs go to dist/.

comma := ,

.PHONY: all test backend-test backend backend-image mobile-test apk clean

all: test backend apk

test: backend-test mobile-test

backend-test:
	docker build --target test backend

# Static-ish Linux binary at dist/sieve
backend:
	docker build --target export --output dist backend

# Runtime image (distroless, ~48 MB) used by deploy/docker-compose.yml
backend-image:
	docker build -t sieve:latest backend

mobile-test:
	docker build --target test mobile

# Android APK at dist/sieve-inbox.apk.
# Optional release signing: make apk KEYSTORE=path/to/upload-keystore.jks KEYPROPS=path/to/key.properties
apk:
	docker build --target export --output dist \
		$(if $(KEYSTORE),--secret id=android_keystore$(comma)src=$(KEYSTORE)) \
		$(if $(KEYPROPS),--secret id=android_key_properties$(comma)src=$(KEYPROPS)) \
		--build-arg BUILD_NUMBER=$(or $(BUILD_NUMBER),1) \
		mobile

clean:
	rm -rf dist
