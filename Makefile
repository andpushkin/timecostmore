# Everything builds in Docker; the host needs only Docker (with BuildKit/buildx).
# Outputs go to dist/.

comma := ,

.PHONY: all test backend-test backend backend-image web mobile-test apk clean

all: test backend web apk

test: backend-test mobile-test

# The backend image is built from the repo root: it also bundles the web app from mobile/.
BACKEND := docker build -f backend/Dockerfile

backend-test:
	$(BACKEND) --target test .

# Static-ish Linux binary at dist/sieve
backend:
	$(BACKEND) --target export --output dist .

# Web app (same Flutter code as the phone apps) at dist/web
web:
	$(BACKEND) --target web-export --output dist/web .

# Runtime image (distroless: server + web app at /srv/web) used by deploy/docker-compose.yml
backend-image:
	$(BACKEND) -t sieve:latest .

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
